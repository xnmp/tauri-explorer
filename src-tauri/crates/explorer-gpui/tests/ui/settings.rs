//! Headless UI tests for the Settings dialog, the Keyboard Shortcuts editor
//! and the shortcut cheatsheet. Each test drives the real window and asserts
//! what the user would see change: the listing, the theme, which key runs
//! which command, and what survives a restart (a fresh `AppState` over the
//! same files).

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::navigation::ViewMode;
use explorer_gpui::model::config_watch::{ManualConfigWatcher, PlatformConfigWatcher};
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::picker::Item;
use explorer_gpui::ui::theme::Tokens;
use explorer_gpui::ui::workspace::{Overlay, WorkspaceView};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Pixels, Point,
    SharedString, TestAppContext, VisualTestContext, WindowBounds, WindowOptions,
};
use serde_json::Value;
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    config: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    /// Announces config changes, unless the fixture runs the platform's
    /// real config watcher.
    config_watch: ManualConfigWatcher,
}

fn s(p: &Path) -> String {
    common::wire(p)
}

fn store_path(config: &Path) -> PathBuf {
    config.join("gpui-state.json")
}

/// root/{alpha/, notes.txt, .hidden}; config/ holds gpui-state.json and
/// settings.json (optionally pre-written).
fn fixture_with(cx: &mut TestAppContext, settings_json: Option<&str>) -> Fixture {
    fixture_prepared(cx, settings_json, |_| {})
}

/// As [`fixture_with`], with `prepare(base)` run before the app starts.
fn fixture_prepared(
    cx: &mut TestAppContext,
    settings_json: Option<&str>,
    prepare: impl FnOnce(&Path),
) -> Fixture {
    fixture_watching(cx, settings_json, prepare, false)
}

/// As [`fixture_prepared`]; `platform_watch` runs the platform's real
/// config watcher (inotify) instead of the manual one.
fn fixture_watching(
    cx: &mut TestAppContext,
    settings_json: Option<&str>,
    prepare: impl FnOnce(&Path),
    platform_watch: bool,
) -> Fixture {
    fixture_config_watch(
        cx,
        settings_json,
        prepare,
        platform_watch,
        ManualConfigWatcher::default(),
    )
}

/// As [`fixture_watching`], with the manual config watcher given.
fn fixture_config_watch(
    cx: &mut TestAppContext,
    settings_json: Option<&str>,
    prepare: impl FnOnce(&Path),
    platform_watch: bool,
    config_watch: ManualConfigWatcher,
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let base = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let root = base.join("files");
    let config = base.join("config");
    fs::create_dir_all(root.join("alpha")).unwrap();
    fs::create_dir_all(&config).unwrap();
    fs::write(root.join("notes.txt"), "notes").unwrap();
    fs::write(root.join(".hidden"), "").unwrap();
    if let Some(json) = settings_json {
        fs::write(config.join("settings.json"), json).unwrap();
    }
    prepare(&base);
    let start = s(&root);
    let store = store_path(&config);
    if platform_watch {
        // The watcher's threads wake the test scheduler.
        cx.executor().allow_parking();
    }
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(Some(store));
        state.settings.new_tab_home = false;
        // Deterministic: blocking work runs on the test scheduler.
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.config_watcher = if platform_watch {
            Rc::new(PlatformConfigWatcher)
        } else {
            Rc::new(config_watch.clone())
        };
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1200.), px(900.)),
        };
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, move |w, cx| {
            cx.new(|cx| WorkspaceView::new(start, w, cx))
        })
        .expect("window")
    });
    let fx = Fixture {
        _dir: dir,
        root,
        config,
        handle,
        ws,
        config_watch,
    };
    settle(cx, &fx);
    fx
}

fn fixture(cx: &mut TestAppContext) -> Fixture {
    fixture_with(cx, None)
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn type_text(cx: &mut TestAppContext, fx: &Fixture, text: &str) {
    cx.update_window(fx.handle, |_, w, cx| w.input(text, cx))
        .unwrap();
    settle(cx, fx);
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run::keys(id));
    settle(cx, fx);
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: &str) {
    let id = ElementId::from(SharedString::from(id.to_string()));
    // A Settings row outside the scrolled body is scrolled into view first,
    // as a user would scroll to it.
    let shift = cx
        .update_window(fx.handle, |_, w, _| {
            let body = w.find_all("settings-body").first().map(|b| b.bounds())?;
            let row = w.try_find(id.clone())?.bounds();
            if row.bottom() > body.bottom() {
                Some(-(row.bottom() - body.bottom() + px(16.)))
            } else if row.top() < body.top() {
                Some(body.top() - row.top() + px(16.))
            } else {
                None
            }
        })
        .unwrap();
    if let Some(dy) = shift {
        cx.update_window(fx.handle, |_, w, cx| {
            w.scroll(
                "settings-body",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), dy)),
                cx,
            )
        })
        .unwrap();
        settle(cx, fx);
    }
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    settle(cx, fx);
}

/// Picks `value` from the dropdown of the Settings row `row` (opens its
/// list, then clicks the option).
fn choose(cx: &mut TestAppContext, fx: &Fixture, row: &str, value: &str) {
    click(cx, fx, &format!("setting-select-{row}"));
    click(cx, fx, &format!("setting-opt-{row}-{value}"));
}

fn exists(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> bool {
    bounds(cx, fx, id).is_some()
}

fn bounds(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Option<Bounds<Pixels>> {
    let id = ElementId::from(SharedString::from(id.to_string()));
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

/// Texts painted inside the element with id `id`.
fn texts_in(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Vec<String> {
    let want = ElementId::from(SharedString::from(id.to_string()));
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

fn names(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    fx.ws.read_with(cx, |ws, cx| {
        let st = &ws.active_pane().read(cx).state;
        (0..st.len())
            .map(|i| explorer_gpui::domain::paths::basename(&st.path_at(i)).to_string())
            .collect()
    })
}

fn overlay(cx: &mut TestAppContext, fx: &Fixture) -> Option<&'static str> {
    use explorer_gpui::domain::settings::Section;
    fx.ws.read_with(cx, |ws, cx| {
        ws.overlay().map(|o| match o {
            Overlay::Settings(v) => match v.read(cx).active_section() {
                Section::Shortcuts => "keybindings",
                Section::Plugins => "plugins",
                _ => "settings",
            },
            Overlay::Cheatsheet(_) => "cheatsheet",
            Overlay::ContentSearch(_) => "content-search",
            Overlay::Recovery(_) => "recovery",
            Overlay::OpenWith(_) => "open-with",
            Overlay::About(_) => "about",
            Overlay::Report(_) => "report",
            Overlay::AiSuggest(_) => "ai-suggest",
            Overlay::Jobs(_) => "jobs",
            Overlay::ImageEditor(_) => "image-editor",
            Overlay::AiColumn(_) => "ai-column",
            Overlay::Workspaces(_) => "workspaces",
            Overlay::PluginSurface(_) => "plugin-surface",
        })
    })
}

fn settings_file(fx: &Fixture) -> Value {
    serde_json::from_slice(&fs::read(fx.config.join("settings.json")).unwrap()).unwrap()
}

/// The overrides in `keybindings.json` (KEYS-R1): the file without its
/// ledger stamp.
fn kb_file(fx: &Fixture) -> Value {
    let mut file: Value =
        serde_json::from_slice(&fs::read(fx.config.join("keybindings.json")).unwrap()).unwrap();
    file.as_object_mut().unwrap().remove("$version");
    file
}

fn state_file(fx: &Fixture) -> Value {
    serde_json::from_slice(&fs::read(store_path(&fx.config)).unwrap()).unwrap()
}

/// A restart: what a new process would load from the same files.
fn reloaded(fx: &Fixture) -> AppState {
    AppState::new(Some(store_path(&fx.config)))
}

fn select_file(cx: &mut TestAppContext, fx: &Fixture, name: &str) {
    let id = format!("entry-{}", s(&fx.root.join(name)));
    click(cx, fx, &id);
}

fn clipboard(cx: &mut TestAppContext) -> Option<Vec<PathBuf>> {
    cx.read(|cx| {
        AppState::get(cx).clipboard.content().map(|c| {
            c.paths
                .iter()
                .map(|p| explorer_gpui::domain::wire::native(p))
                .collect()
        })
    })
}

/// Rows inside `container` span it, and their control columns line up.
/// Rows span `container` and their controls end at one right edge; with
/// `same_width`, the controls also share a width (a column of their own).
/// Settings rows do not: each control keeps its own width (KIT-B-R9).
fn assert_rows_span_and_align(
    cx: &mut TestAppContext,
    fx: &Fixture,
    container: &str,
    rows: &[(String, String)],
    same_width: bool,
) {
    let outer = bounds(cx, fx, container).expect("container rendered");
    let mut right_edges = Vec::new();
    let mut widths = Vec::new();
    for (row, control) in rows {
        let r = bounds(cx, fx, row).unwrap_or_else(|| panic!("{row} rendered"));
        let c = bounds(cx, fx, control).unwrap_or_else(|| panic!("{control} rendered"));
        assert!(
            r.size.width > outer.size.width * 0.8,
            "{row} spans its container ({:?} of {:?})",
            r.size.width,
            outer.size.width
        );
        assert!(r.origin.x >= outer.origin.x && r.right() <= outer.right() + px(1.));
        assert!(
            c.right() <= r.right() + px(1.),
            "{control} sits inside {row}"
        );
        right_edges.push(c.right());
        widths.push(c.size.width);
    }
    assert!(
        right_edges.windows(2).all(|w| (w[0] - w[1]).abs() < px(1.)),
        "control columns align: {right_edges:?}"
    );
    assert!(
        !same_width || widths.windows(2).all(|w| (w[0] - w[1]).abs() < px(1.)),
        "control columns share a width: {widths:?}"
    );
}

// ── Settings dialog ───────────────────────────────────────────────────────

/// #2271, #2373: the scrollbar's 8px gutter sits inside the settings body's
/// right padding (`24px + 1px border + 16px row inset + 8px gutter = 49px`),
/// in a section that scrolls and in one that does not: switching between them
/// moves nothing.
#[gpui_kit::test]
fn the_settings_body_keeps_its_gutter_in_every_section(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-,");
    assert_eq!(overlay(cx, &fx), Some("settings"));
    click(cx, &fx, "settings-nav-behavior");
    let body = bounds(cx, &fx, "settings-body").expect("the body");
    let toggle = bounds(cx, &fx, "setting-toggle-show-hidden").expect("a switch");
    let gap = f32::from(body.right() - toggle.right());
    assert!(
        (gap - 49.).abs() <= 1.5,
        "overflowing Behavior switch {toggle:?} in body {body:?}: {gap}px"
    );
    // Navigation Bar has only 4 rows: nothing scrolls.
    click(cx, &fx, "settings-nav-nav-bar");
    let body = bounds(cx, &fx, "settings-body").expect("the body");
    let toggle = bounds(cx, &fx, "setting-toggle-nav-back").expect("a switch");
    let gap = f32::from(body.right() - toggle.right());
    assert!(
        (gap - 49.).abs() <= 1.5,
        "non-overflowing NavBar switch {toggle:?} in body {body:?}: {gap}px"
    );
}

#[gpui_kit::test]
fn ctrl_comma_opens_settings_and_show_hidden_changes_the_listing_and_persists(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    assert!(!names(cx, &fx).contains(&".hidden".to_string()));
    keys(cx, &fx, "ctrl-,");
    assert_eq!(overlay(cx, &fx), Some("settings"));
    type_text(cx, &fx, "hidden files");
    click(cx, &fx, "setting-toggle-show-hidden");
    assert!(
        names(cx, &fx).contains(&".hidden".to_string()),
        "the listing shows dotfiles at once"
    );
    assert_eq!(settings_file(&fx)["showHidden"], Value::Bool(true));
    assert!(reloaded(&fx).settings.show_hidden, "survives a restart");
    click(cx, &fx, "setting-toggle-show-hidden");
    assert!(!names(cx, &fx).contains(&".hidden".to_string()));
    assert!(!reloaded(&fx).settings.show_hidden);
}

/// Ctrl+F inside Settings focuses its own search, never the file-list
/// filter behind the dialog (`1e4fe6791`).
#[gpui_kit::test]
fn ctrl_f_in_settings_focuses_its_search(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    keys(cx, &fx, "ctrl-f");
    type_text(cx, &fx, "hidden");
    let query = fx.ws.read_with(cx, |ws, cx| match ws.overlay() {
        Some(explorer_gpui::ui::workspace::Overlay::Settings(v)) => v.read(cx).query().to_string(),
        _ => String::new(),
    });
    assert_eq!(query, "hidden", "the typing went to the settings search");
    let filter_open = fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).state.filter_open);
    assert!(!filter_open, "the file-list filter stayed closed");
}

#[gpui_kit::test]
fn the_palette_command_opens_settings_and_escape_clears_the_filter_then_closes(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    click(cx, &fx, "settings-nav-appearance");
    assert!(exists(cx, &fx, "setting-theme"));
    click(cx, &fx, "settings-filter");
    type_text(cx, &fx, "hidden");
    assert!(exists(cx, &fx, "setting-show-hidden"));
    assert!(!exists(cx, &fx, "setting-theme"), "Theme is filtered out");
    assert!(
        !exists(cx, &fx, "settings-section-nav-bar"),
        "empty sections hide"
    );
    keys(cx, &fx, "escape");
    assert_eq!(overlay(cx, &fx), Some("settings"), "first Escape clears");
    assert!(exists(cx, &fx, "setting-theme"));
    keys(cx, &fx, "escape");
    assert_eq!(overlay(cx, &fx), None, "second Escape closes");
    type_text(cx, &fx, "xyznonexistent123");
    assert_eq!(overlay(cx, &fx), None);
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "xyznonexistent123");
    assert!(texts_in(cx, &fx, "settings-body").contains(&"No settings match".to_string()));

    // The dialog owns the keyboard (`resolveWindowKey`: a modal passes every
    // window key but Escape): neither the palette's key nor Ctrl+T runs.
    let tabs = fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len());
    keys(cx, &fx, "ctrl-shift-p");
    keys(cx, &fx, "ctrl-t");
    assert!(
        fx.ws.read_with(cx, |ws, _| ws.picker().is_none()),
        "no palette over Settings"
    );
    assert_eq!(overlay(cx, &fx), Some("settings"), "Settings stays open");
    assert_eq!(
        fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        tabs,
        "no tab opens behind it"
    );
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    assert_eq!(overlay(cx, &fx), None);
    keys(cx, &fx, "ctrl-shift-p");
    assert!(
        fx.ws.read_with(cx, |ws, _| ws.picker().is_some()),
        "the palette opens once Settings is closed"
    );
}

#[gpui_kit::test]
fn theme_and_zoom_rows_restyle_the_window_and_persist(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    click(cx, &fx, "settings-nav-appearance");
    assert!(!cx.read(|cx| Tokens::get(cx).t.dark));
    choose(cx, &fx, "theme", "dark");
    assert!(
        cx.read(|cx| Tokens::get(cx).t.dark),
        "the window turns dark"
    );
    filter_settings(cx, &fx, "zoom");
    click(cx, &fx, "setting-inc-zoom");
    assert_eq!(cx.read(|cx| Tokens::get(cx).scale), 1.1);
    assert_eq!(texts_in(cx, &fx, "setting-value-zoom"), ["110"]);
    let file = settings_file(&fx);
    assert_eq!(file["theme"], Value::from("dark"));
    assert_eq!(file["zoomLevel"], Value::from(110));
    // System follows the window's appearance (light in the test platform).
    click(cx, &fx, "settings-nav-appearance");
    choose(cx, &fx, "theme", "system");
    assert!(!cx.read(|cx| Tokens::get(cx).t.dark));
    let restarted = reloaded(&fx).settings;
    assert_eq!(
        (restarted.theme.as_str(), restarted.zoom_level),
        ("system", 110.)
    );
}

#[gpui_kit::test]
fn the_toggle_theme_command_and_ctrl_zero_go_through_the_same_settings(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ToggleTheme);
    assert!(cx.read(|cx| Tokens::get(cx).t.dark));
    keys(cx, &fx, "ctrl-=");
    assert_eq!(cx.read(|cx| Tokens::get(cx).scale), 1.1);
    keys(cx, &fx, "ctrl-0");
    assert_eq!(cx.read(|cx| Tokens::get(cx).scale), 1.0);
    assert_eq!(settings_file(&fx)["theme"], Value::from("dark"));
    // Picked from the palette, the second toggle flips it straight back.
    run(cx, &fx, CommandId::CommandPalette);
    type_text(cx, &fx, "Toggle Theme");
    keys(cx, &fx, "enter");
    assert!(
        !cx.read(|cx| Tokens::get(cx).t.dark),
        "one palette run is enough"
    );
    assert_eq!(settings_file(&fx)["theme"], Value::from("light"));
}

/// The default view seeds a pane that opens without a source
/// (`explorer.svelte.ts`: `seed?.viewMode ?? settingsStore.viewMode`), so
/// it is saved and the next launch opens in it; a tab opened on the source
/// pane's own folder is seeded with that pane's view instead
/// (`createAndRegisterExplorer`, `window-tabs.svelte.ts`).
#[gpui_kit::test]
fn default_view_seeds_unsourced_panes_and_a_same_folder_tab_keeps_its_source_view(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "default view");
    choose(cx, &fx, "default-view", "tiles");
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    assert_eq!(settings_file(&fx)["viewMode"], Value::from("tiles"));
    run(cx, &fx, CommandId::NewTab);
    let view = fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).state.view);
    assert_eq!(view, ViewMode::Details, "seeded from the Details source");

    let relaunched = fixture_with(cx, Some(r#"{"viewMode":"tiles"}"#));
    let view = relaunched
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).state.view);
    assert_eq!(view, ViewMode::Tiles, "an unsourced pane takes the default");
}

#[gpui_kit::test]
fn nav_bar_button_rows_add_and_remove_buttons(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    assert!(exists(cx, &fx, "back") && !exists(cx, &fx, "refresh"));
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "refresh");
    click(cx, &fx, "setting-toggle-nav-refresh");
    keys(cx, &fx, "escape");
    type_text(cx, &fx, "back navigation");
    click(cx, &fx, "setting-toggle-nav-back");
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    assert!(exists(cx, &fx, "refresh"), "Refresh button shown");
    assert!(!exists(cx, &fx, "back"), "Back button hidden");
    assert_eq!(
        settings_file(&fx)["navBarButtons"],
        serde_json::json!({"back": false, "forward": true, "up": true, "refresh": true})
    );
}

#[gpui_kit::test]
fn recent_items_stepper_clamps_to_its_bounds(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "Recent Items in Sidebar");
    assert_eq!(texts_in(cx, &fx, "setting-value-recent-items"), ["6"]);
    for _ in 0..8 {
        click(cx, &fx, "setting-dec-recent-items");
    }
    assert_eq!(texts_in(cx, &fx, "setting-value-recent-items"), ["0"]);
    assert_eq!(settings_file(&fx)["recentItemsCount"], Value::from(0));
}

#[gpui_kit::test]
fn hiding_the_address_bar_retires_ctrl_l(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    assert!(exists(cx, &fx, "breadcrumbs"));
    assert!(exists(cx, &fx, "back") && exists(cx, &fx, "forward"));
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "address bar");
    click(cx, &fx, "setting-toggle-show-address-bar");
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    // A:062, `652c88d0b`: the whole navigation bar goes, Back and Forward
    // with it, not just the address.
    assert!(
        !exists(cx, &fx, "back") && !exists(cx, &fx, "forward"),
        "the navigation buttons are gone"
    );
    assert!(!exists(cx, &fx, "breadcrumbs"), "the bar is gone");
    assert_eq!(settings_file(&fx)["showAddressBar"], Value::Bool(false));
    // Ctrl+L has no field to focus, so the list keeps the keyboard.
    select_file(cx, &fx, "notes.txt");
    keys(cx, &fx, "ctrl-l");
    keys(cx, &fx, "ctrl-h");
    assert!(
        names(cx, &fx).contains(&".hidden".to_string()),
        "keys still reach the list"
    );
    // A:066: the palette's Toggle Address Bar brings it back, in this pane
    // only (#2387).
    run(cx, &fx, CommandId::ToggleAddressBar);
    assert!(exists(cx, &fx, "breadcrumbs") && exists(cx, &fx, "back"));
    assert_eq!(settings_file(&fx)["showAddressBar"], Value::Bool(false));
}

#[gpui_kit::test]
fn the_yazi_row_applies_to_open_panes(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let path = |cx: &mut TestAppContext, fx: &Fixture| {
        fx.ws.read_with(cx, |ws, cx| {
            ws.active_pane().read(cx).state.path().to_string()
        })
    };
    select_file(cx, &fx, "alpha");
    keys(cx, &fx, "right");
    assert_eq!(
        path(cx, &fx),
        s(&fx.root.join("alpha")),
        "on by default: Right opens"
    );
    keys(cx, &fx, "left");
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "yazi");
    click(cx, &fx, "setting-toggle-yazi-navigation");
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    select_file(cx, &fx, "alpha");
    keys(cx, &fx, "right");
    assert_eq!(
        path(cx, &fx),
        s(&fx.root),
        "off: the open pane stops opening on Right"
    );
}

#[gpui_kit::test]
fn the_git_graph_flag_gates_its_command(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let graph_offered = |cx: &mut TestAppContext, fx: &Fixture| {
        run(cx, fx, CommandId::CommandPalette);
        type_text(cx, fx, "Toggle Commit Graph");
        let picker = fx.ws.read_with(cx, |ws, _| ws.picker()).expect("palette");
        let offered = picker.read_with(cx, |p, _| {
            p.items.contains(&Item::Command(CommandId::GitShowGraph))
        });
        keys(cx, fx, "escape");
        offered
    };
    assert!(!graph_offered(cx, &fx), "off on a fresh profile");
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "Git Commit Graph");
    // Off, on again: turning it off must not pull focus out of the dialog.
    click(cx, &fx, "setting-toggle-enable-git-graph");
    click(cx, &fx, "setting-toggle-enable-git-graph");
    click(cx, &fx, "setting-toggle-enable-git-graph");
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    assert_eq!(overlay(cx, &fx), None, "Escape still reaches the dialog");
    assert!(graph_offered(cx, &fx), "offered once enabled");
    assert_eq!(settings_file(&fx)["enableGitGraph"], Value::Bool(true));
}

#[gpui_kit::test]
fn the_webview_settings_file_is_shared_and_its_other_keys_survive(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        Some(
            r#"{"showHidden": true, "theme": "nord", "terminalApp": "kitty", "settingsVersion": 3}"#,
        ),
    );
    assert!(
        names(cx, &fx).contains(&".hidden".to_string()),
        "showHidden read"
    );
    assert!(cx.read(|cx| Tokens::get(cx).t.dark), "nord draws dark");
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "theme");
    assert!(texts_in(cx, &fx, "setting-theme")
        .iter()
        .any(|t| t == "Theme"));
    choose(cx, &fx, "theme", "light");
    let file = settings_file(&fx);
    assert_eq!(file["theme"], Value::from("light"));
    assert_eq!(
        file["terminalApp"],
        Value::from("kitty"),
        "WebView keys survive"
    );
    assert_eq!(file["settingsVersion"], Value::from(3));
}

/// Runs the app (and its 150 ms reload debounce) in real time until
/// `done`, for tests on the platform's real config watcher.
#[cfg(target_os = "linux")]
fn wait_until(
    cx: &mut TestAppContext,
    fx: &Fixture,
    what: &str,
    mut step: impl FnMut(),
    mut done: impl FnMut(&mut TestAppContext) -> bool,
) {
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        step();
        for _ in 0..4 {
            std::thread::sleep(Duration::from_millis(60));
            cx.executor().advance_clock(Duration::from_millis(200));
            settle(cx, fx);
            if done(cx) {
                return;
            }
        }
        assert!(std::time::Instant::now() < deadline, "never: {what}");
    }
}

/// A `settings.json` symlinked into a dotfile repository reloads when its
/// target is edited, and after the link is retargeted the watch follows the
/// new target (L:604, L:938, R:tauri-14, `9e27bbef3`, `67ee4a970`). Real
/// inotify through the platform's config watcher; every write goes through
/// the canonical target, never the link.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn a_symlinked_settings_json_reloads_when_its_target_changes(cx: &mut TestAppContext) {
    let fx = fixture_watching(
        cx,
        None,
        |base| {
            for d in ["dotfiles", "dotfiles2"] {
                fs::create_dir(base.join(d)).unwrap();
            }
            fs::write(base.join("dotfiles/settings.json"), "{}").unwrap();
            fs::write(
                base.join("dotfiles2/settings.json"),
                r#"{"showHidden": true, "showStatusBar": false}"#,
            )
            .unwrap();
            std::os::unix::fs::symlink(
                "../dotfiles/settings.json",
                base.join("config/settings.json"),
            )
            .unwrap();
        },
        true,
    );
    let base = fx.config.parent().unwrap().to_path_buf();
    assert!(!names(cx, &fx).contains(&".hidden".to_string()));
    fs::write(
        base.join("dotfiles/settings.json"),
        r#"{"showHidden": true}"#,
    )
    .unwrap();
    wait_until(
        cx,
        &fx,
        "the target's edit adopted",
        || {},
        |cx| names(cx, &fx).contains(&".hidden".to_string()),
    );

    // Retarget the link: the config folder sees it, and the new file applies.
    fs::remove_file(fx.config.join("settings.json")).unwrap();
    std::os::unix::fs::symlink(
        "../dotfiles2/settings.json",
        fx.config.join("settings.json"),
    )
    .unwrap();
    wait_until(
        cx,
        &fx,
        "the retarget adopted",
        || {},
        |cx| !cx.read(|cx| AppState::get(cx).settings.show_status_bar),
    );
    // The watch follows: an edit made only to the new target applies, once
    // the platform has re-resolved the link (every 2 s).
    let target = base.join("dotfiles2/settings.json");
    wait_until(
        cx,
        &fx,
        "the new target's edit adopted",
        || {
            fs::write(&target, r#"{"showHidden": true, "showStatusBar": true}"#).unwrap();
        },
        |cx| cx.read(|cx| AppState::get(cx).settings.show_status_bar),
    );
    assert_eq!(
        fs::read_to_string(fx.config.join("settings.json")).unwrap(),
        r#"{"showHidden": true, "showStatusBar": true}"#,
        "adopting never writes back"
    );
}

/// The platform reports every reloadable config file; only `settings.json`
/// is this shell's. A change named for another file reloads nothing.
#[gpui_kit::test]
fn only_a_settings_json_change_reloads_settings(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    assert_eq!(
        fx.config_watch.watched(),
        std::slice::from_ref(&fx.config),
        "the config folder is watched"
    );
    fs::write(fx.config.join("settings.json"), r#"{"showHidden": true}"#).unwrap();
    for other in ["bookmarks.json", "folder-views.json", "themes/mine.css"] {
        assert_eq!(fx.config_watch.changed(other), 1);
    }
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(!names(cx, &fx).contains(&".hidden".to_string()));
    fx.config_watch.changed("settings.json");
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(names(cx, &fx).contains(&".hidden".to_string()));
}

#[gpui_kit::test]
fn an_external_edit_to_settings_json_applies_live(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    assert!(!names(cx, &fx).contains(&".hidden".to_string()));
    fs::write(
        fx.config.join("settings.json"),
        r#"{"showHidden": true, "showStatusBar": false}"#,
    )
    .unwrap();
    assert_eq!(
        fx.config_watch.changed("settings.json"),
        1,
        "the config folder is watched"
    );
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(names(cx, &fx).contains(&".hidden".to_string()));
    assert!(!cx.read(|cx| AppState::get(cx).settings.show_status_bar));
    // A malformed edit changes nothing and is never overwritten.
    fs::write(fx.config.join("settings.json"), "{oops").unwrap();
    fx.config_watch.changed("settings.json");
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(names(cx, &fx).contains(&".hidden".to_string()));
    run(cx, &fx, CommandId::ToggleHidden);
    assert_eq!(
        fs::read_to_string(fx.config.join("settings.json")).unwrap(),
        "{oops"
    );
    assert!(
        texts_in(cx, &fx, "settings-error").is_empty(),
        "the error shows in the dialog only while it is open"
    );
    run(cx, &fx, CommandId::OpenSettings);
    assert!(texts_in(cx, &fx, "settings-error")
        .iter()
        .any(|t| t.starts_with("Settings could not be saved")));

    // Repairing the file by hand adopts it, but the toggle it never
    // received is kept and written, and the error clears.
    fs::write(
        fx.config.join("settings.json"),
        r#"{"showHidden": true, "showStatusBar": true}"#,
    )
    .unwrap();
    fx.config_watch.changed("settings.json");
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(
        cx.read(|cx| AppState::get(cx).settings.show_status_bar),
        "adopted"
    );
    assert!(
        !names(cx, &fx).contains(&".hidden".to_string()),
        "the unsaved toggle is not reverted"
    );
    assert_eq!(settings_file(&fx)["showHidden"], Value::Bool(false));
    assert!(
        texts_in(cx, &fx, "settings-error").is_empty(),
        "the error clears"
    );
}

/// #2271: the Settings dialog opens on its first sidebar section (AI), showing
/// one section at a time; switching to Appearance shows Appearance only.
#[gpui_kit::test]
fn settings_open_at_the_ai_section_first(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    assert!(exists(cx, &fx, "settings-section-ai"), "AI opens first");
    assert!(
        !exists(cx, &fx, "settings-section-appearance"),
        "one section at a time"
    );
    // #2335: the sidebar names the section, so the header does not repeat it.
    assert!(texts_in(cx, &fx, "settings-nav").contains(&"AI".to_string()));
    assert!(!texts_in(cx, &fx, "settings-header").contains(&"AI".to_string()));
    let texts = texts_in(cx, &fx, "settings-section-ai");
    for t in [
        "Language models are not available in this build",
        "Retry loading",
    ] {
        assert!(texts.contains(&t.to_string()), "{t} in {texts:?}");
    }
    click(cx, &fx, "settings-nav-appearance");
    assert!(exists(cx, &fx, "settings-section-appearance"));
    assert!(!exists(cx, &fx, "settings-section-ai"));
    assert!(!texts_in(cx, &fx, "settings-header").contains(&"Appearance".to_string()));
    keys(cx, &fx, "ctrl-f");
    type_text(cx, &fx, "zzz");
    assert!(texts_in(cx, &fx, "settings-header").contains(&"Search results".to_string()));
}

#[gpui_kit::test]
fn settings_rows_span_the_dialog_and_controls_align(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    click(cx, &fx, "settings-nav-appearance");
    let rows: Vec<(String, String)> = [
        "theme",
        "zoom",
        "show-sidebar",
        "show-address-bar",
        "show-status-bar",
    ]
    .iter()
    .map(|id| (format!("setting-{id}"), format!("setting-control-{id}")))
    .collect();
    assert_rows_span_and_align(cx, &fx, "settings-body", &rows, false);
    let card = bounds(cx, &fx, "settings").unwrap();
    let window = cx
        .update_window(fx.handle, |_, w, _| w.viewport_size())
        .unwrap();
    let centre = card.origin.x + card.size.width / 2.;
    assert!(
        (centre - window.width / 2.).abs() < px(2.),
        "the dialog is centred"
    );
}

/// RM-26, RM-28 (`new-features.spec.ts` "theme selector shows available
/// themes"): the Theme row is a dropdown of every theme the picker offers,
/// and a choice from it restyles the window and persists.
#[gpui_kit::test]
fn the_theme_dropdown_offers_every_theme_and_applies_the_choice(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    click(cx, &fx, "settings-nav-appearance");
    assert!(
        !exists(cx, &fx, "setting-options-theme"),
        "closed until clicked"
    );
    click(cx, &fx, "setting-select-theme");
    let offered = texts_in(cx, &fx, "setting-options-theme");
    let catalog: Vec<String> = cx.read(|cx| {
        AppState::get(cx)
            .themes
            .themes()
            .iter()
            .map(|t| t.name.clone())
            .collect()
    });
    assert!(catalog.len() > 3, "{catalog:?}");
    for name in &catalog {
        assert!(offered.contains(name), "{name} offered: {offered:?}");
    }
    assert!(offered.iter().any(|t| t.to_lowercase().contains("hacker")));
    click(cx, &fx, "setting-opt-theme-hacker");
    assert!(
        !exists(cx, &fx, "setting-options-theme"),
        "a choice closes the list"
    );
    assert_eq!(settings_file(&fx)["theme"], Value::from("hacker"));
    assert_eq!(reloaded(&fx).settings.theme, "hacker");
    let shown = texts_in(cx, &fx, "setting-select-theme");
    assert!(
        shown.iter().any(|t| t.to_lowercase().contains("hacker")),
        "{shown:?}"
    );
    assert!(
        cx.read(|cx| Tokens::get(cx).t.dark),
        "Hacker is a dark theme"
    );
}

/// RM-28: choice rows are dropdowns: Escape closes an open list before it
/// closes the dialog, and an outside click closes it without choosing.
#[gpui_kit::test]
fn a_dropdown_closes_on_escape_or_an_outside_click_without_choosing(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "default view");
    click(cx, &fx, "setting-select-default-view");
    assert_eq!(
        texts_in(cx, &fx, "setting-options-default-view"),
        ["Details", "List", "Tiles", "Images"]
    );
    keys(cx, &fx, "escape");
    assert!(!exists(cx, &fx, "setting-options-default-view"));
    assert_eq!(overlay(cx, &fx), Some("settings"), "the dialog stays");
    click(cx, &fx, "setting-select-default-view");
    click(cx, &fx, "settings-filter");
    assert!(!exists(cx, &fx, "setting-options-default-view"));
    assert_eq!(settings_file_or_empty(&fx).get("viewMode"), None);
    assert_rows_span_and_align(
        cx,
        &fx,
        "settings-body",
        &[(
            "setting-default-view".into(),
            "setting-control-default-view".into(),
        )],
        false,
    );
}

/// Sets the Settings filter (as typing into it would), so a row below the
/// fold is in view.
fn filter_settings(cx: &mut TestAppContext, fx: &Fixture, query: &str) {
    let ws = fx.ws.clone();
    cx.update_window(fx.handle, |_, w, cx| {
        if let Some(Overlay::Settings(v)) = ws.read(cx).overlay().cloned() {
            v.update(cx, |v, cx| v.set_query(query, w, cx));
        }
    })
    .unwrap();
    settle(cx, fx);
}

/// #2093: a save the platform refused (a broken `settings.json`) stays
/// pending and is retried with backoff, as the WebView's
/// `config-merge-sync.ts` retries: 1 s, then 2 s, and so on. A fix made with
/// no reload in between (the watcher missed it) still gets the change, and
/// the broken file is never overwritten meanwhile.
#[gpui_kit::test]
fn a_refused_settings_save_is_retried_with_backoff(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.config.join("settings.json"), "{oops").unwrap();
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_hidden = true));
    assert!(cx
        .read(|cx| AppState::get(cx).settings_error.clone())
        .is_some_and(|e| e.contains("not a JSON object")));
    cx.executor().advance_clock(Duration::from_millis(1100));
    settle(cx, &fx);
    assert_eq!(
        fs::read_to_string(fx.config.join("settings.json")).unwrap(),
        "{oops",
        "the first retry is refused too; the file is left alone"
    );
    fs::write(
        fx.config.join("settings.json"),
        r#"{"settingsVersion": 3, "theme": "dark"}"#,
    )
    .unwrap();
    cx.executor().advance_clock(Duration::from_millis(1100));
    settle(cx, &fx);
    assert_eq!(
        settings_file_or_empty(&fx).get("showHidden"),
        None,
        "the second retry waits 2 s"
    );
    cx.executor().advance_clock(Duration::from_millis(1000));
    settle(cx, &fx);
    let on_disk = settings_file(&fx);
    assert_eq!(
        (&on_disk["showHidden"], &on_disk["theme"]),
        (&Value::Bool(true), &Value::from("dark"))
    );
    assert_eq!(cx.read(|cx| AppState::get(cx).settings_error.clone()), None);
}

/// A slider step's background write is retried like any other refused save,
/// and carries the steps made while it waited.
#[gpui_kit::test]
fn a_refused_background_settings_write_is_retried(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let file = fx.config.join("settings.json");
    fs::write(&file, "{oops").unwrap();
    cx.update(|cx| AppState::update_settings_soon(cx, |s| s.background_opacity = 40.));
    settle(cx, &fx);
    assert!(cx.read(|cx| AppState::get(cx).settings_error.is_some()));
    cx.update(|cx| AppState::update_settings_soon(cx, |s| s.background_opacity = 45.));
    settle(cx, &fx);
    assert_eq!(fs::read_to_string(&file).unwrap(), "{oops");
    fs::write(&file, r#"{"settingsVersion": 3, "theme": "dark"}"#).unwrap();
    cx.executor().advance_clock(Duration::from_millis(1100));
    settle(cx, &fx);
    let on_disk = settings_file(&fx);
    assert_eq!(
        (&on_disk["backgroundOpacity"], &on_disk["theme"]),
        (&Value::from(45), &Value::from("dark"))
    );
    assert_eq!(cx.read(|cx| AppState::get(cx).settings_error.clone()), None);
}

fn settings_file_or_empty(fx: &Fixture) -> serde_json::Map<String, Value> {
    fs::read(fx.config.join("settings.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// RM-28: Preview Font Size is a slider (8-24, `SettingsDialog.svelte`):
/// a press on the track sets the size there, the description names it, and
/// it persists.
#[gpui_kit::test]
fn preview_font_size_is_a_slider(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "preview font");
    let track = bounds(cx, &fx, "setting-slider-preview-font-size").expect("a slider");
    assert!(
        (track.size.width - px(140.)).abs() < px(1.),
        "`.range-input` is 140px: {track:?}"
    );
    assert!(
        !exists(cx, &fx, "setting-inc-preview-font-size"),
        "not a stepper"
    );
    let id = ElementId::from(SharedString::from("setting-slider-preview-font-size"));
    cx.update_window(fx.handle, |_, w, cx| {
        w.click_at(
            id.clone(),
            gpui_kit::point(track.size.width - px(1.), track.size.height / 2.),
            cx,
        )
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(
        cx.read(|cx| AppState::get(cx).settings.preview_font_size),
        24.0
    );
    cx.update_window(fx.handle, |_, w, cx| {
        w.click_at(
            id.clone(),
            gpui_kit::point(px(0.), track.size.height / 2.),
            cx,
        )
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(
        cx.read(|cx| AppState::get(cx).settings.preview_font_size),
        8.0
    );
    assert!(texts_in(cx, &fx, "setting-preview-font-size")
        .iter()
        .any(|t| t.ends_with("(8px)")));
    assert_eq!(settings_file(&fx)["previewFontSize"], Value::from(8.0));
}

/// PIX-2(q), settings-slider of parity run 2026-12-13-143452: WebKit's
/// track spans the whole 140px range (x984-1180 at 140%, flush with the
/// toggles' right edge), not the 120px a thumb's width short of it; at 12px
/// on 8-24 the accent fill runs from its left end to the thumb's centre
/// (x1040: 10px + a quarter of the 120px travel).
#[gpui_kit::test]
fn the_slider_track_spans_the_whole_range(cx: &mut TestAppContext) {
    use common::paint::{painted_quads, same};
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "preview font");
    let range = bounds(cx, &fx, "setting-slider-preview-font-size").expect("a slider");
    let t = cx.read(|cx| Tokens::get(cx).t);
    let p = explorer_gpui::ui::slider::paint(&t);
    let (quads, scale) = painted_quads(cx, fx.handle);
    let painted = |c: explorer_gpui::domain::theme::Rgba| {
        let c = explorer_gpui::ui::theme::hsla(c);
        quads
            .iter()
            .filter(|q| q.background.as_solid().is_some_and(|b| same(b, c)))
            .map(|q| (q.bounds.origin.x.0 / scale, q.bounds.size.width.0 / scale))
            .find(|(x, _)| (*x - f32::from(range.left())).abs() < 1.)
            .unwrap_or_else(|| panic!("{c:?} painted at the range's left {range:?}"))
    };
    let (_, rail) = painted(p.track);
    assert!(
        (rail - 140.).abs() < 0.5,
        "the track is the range's 140px: {rail}"
    );
    let (_, fill) = painted(p.fill);
    assert!(
        (fill - (10. + 0.25 * 120.)).abs() < 0.5,
        "the fill ends under the thumb's centre: {fill}"
    );
}

/// KIT-8: the range takes WebKit's keys once a press has focused it
/// (`RangeInputType::handleKeydownEvent`): arrows a step, Page Up/Down a
/// tenth of the range on the step, Home/End the ends, each written to
/// `settings.json`; its `:focus-visible` ring shows once a key is pressed
/// and hides on the next press, as a browser's modality does: the search
/// typed before the click is a key, yet the click shows no ring (KIT-B-R7:
/// a press inside the Settings overlay resets the window's modality).
#[gpui_kit::test]
fn the_preview_font_slider_takes_webkits_keys(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "preview font");
    let track = bounds(cx, &fx, "slider").expect("a slider");
    let id = ElementId::from(SharedString::from("slider"));
    cx.update_window(fx.handle, |_, w, cx| {
        w.click_at(
            id.clone(),
            gpui_kit::point(px(0.), track.size.height / 2.),
            cx,
        )
    })
    .unwrap();
    settle(cx, &fx);
    assert!(
        !exists(cx, &fx, "slider-focus-ring"),
        "a press after typing shows no ring"
    );
    let size = |cx: &mut TestAppContext| cx.read(|cx| AppState::get(cx).settings.preview_font_size);
    assert_eq!(size(cx), 8.0);
    for (key, want) in [
        ("right", 9.0),
        ("up", 10.0),
        ("left", 9.0),
        ("pageup", 11.0),
        ("end", 24.0),
        ("right", 24.0),
        ("pagedown", 22.0),
        ("home", 8.0),
        ("down", 8.0),
    ] {
        keys(cx, &fx, key);
        assert_eq!(size(cx), want, "after {key}");
    }
    assert!(exists(cx, &fx, "slider-focus-ring"), "a key shows the ring");
    keys(cx, &fx, "end");
    assert_eq!(settings_file(&fx)["previewFontSize"], Value::from(24.0));
    assert!(texts_in(cx, &fx, "setting-preview-font-size")
        .iter()
        .any(|t| t.ends_with("(24px)")));
    assert_eq!(overlay(cx, &fx), Some("settings"), "keys stay in the range");
    // A press on the focused range hides the ring again.
    let track = bounds(cx, &fx, "slider").expect("a slider");
    cx.update_window(fx.handle, |_, w, cx| {
        w.click_at(
            id.clone(),
            gpui_kit::point(track.size.width - px(1.), track.size.height / 2.),
            cx,
        )
    })
    .unwrap();
    settle(cx, &fx);
    assert!(
        !exists(cx, &fx, "slider-focus-ring"),
        "a press hides the ring"
    );
}

/// RM-25: every row the WebView's Settings offers appears, rows for
/// features this shell has not ported included, each wired to its key in
/// the shared `settings.json`.
#[gpui_kit::test]
fn the_webview_only_rows_appear_and_store_their_settings(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    for (nav, ids) in [
        (
            "settings-nav-appearance",
            &["icon-theme", "background-opacity", "background-image"][..],
        ),
        (
            "settings-nav-behavior",
            &[
                "auto-enter-single-subdir",
                "auto-update",
                "default-pane-layout",
                "show-manually-hidden",
                "quick-open-debug",
                "warm-window",
                "terminal-app",
                "ffmpeg-path",
            ][..],
        ),
    ] {
        click(cx, &fx, nav);
        for id in ids {
            assert!(exists(cx, &fx, &format!("setting-{id}")), "{id} has a row");
        }
    }
    // Switches.
    for (query, id) in [
        ("Install Updates Automatically", "auto-update"),
        ("Auto-Enter Single Subfolder", "auto-enter-single-subdir"),
        ("Pre-warm New Windows", "warm-window"),
    ] {
        filter_settings(cx, &fx, query);
        click(cx, &fx, &format!("setting-toggle-{id}"));
    }
    let file = settings_file(&fx);
    assert_eq!(
        (
            &file["autoUpdate"],
            &file["autoEnterSingleSubdir"],
            &file["warmWindow"]
        ),
        (&Value::Bool(false), &Value::Bool(true), &Value::Bool(false))
    );
    // Dropdowns.
    filter_settings(cx, &fx, "Icon Theme");
    choose(cx, &fx, "icon-theme", "minimal");
    assert_eq!(settings_file(&fx)["iconTheme"], Value::from("minimal"));
    filter_settings(cx, &fx, "Terminal Application");
    click(cx, &fx, "setting-select-terminal-app");
    assert_eq!(
        texts_in(cx, &fx, "setting-options-terminal-app")
            .first()
            .map(String::as_str),
        Some("Auto-detect")
    );
    keys(cx, &fx, "escape");
    // The wallpaper field saves on Enter, then Wallpaper Blur appears; the
    // clear button empties both.
    filter_settings(cx, &fx, "Background Image");
    assert!(!exists(cx, &fx, "setting-wallpaper-blur"));
    click(cx, &fx, "setting-text-background-image");
    type_text(cx, &fx, "/pictures/wall.png");
    keys(cx, &fx, "enter");
    assert_eq!(
        settings_file(&fx)["backgroundImage"],
        Value::from("/pictures/wall.png")
    );
    assert!(
        exists(cx, &fx, "setting-wallpaper-blur"),
        "blur shows with a wallpaper"
    );
    click(cx, &fx, "setting-clear-background-image");
    assert_eq!(settings_file(&fx)["backgroundImage"], Value::from(""));
    assert!(!exists(cx, &fx, "setting-wallpaper-blur"));
    // A field also saves when it loses focus.
    // Focus and blur reach their listeners only in an active window.
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    filter_settings(cx, &fx, "ffmpeg for video");
    click(cx, &fx, "setting-text-ffmpeg-path");
    type_text(cx, &fx, "/opt/ffmpeg");
    click(cx, &fx, "settings-filter");
    assert_eq!(settings_file(&fx)["ffmpegPath"], Value::from("/opt/ffmpeg"));
    let restarted = reloaded(&fx).settings;
    assert_eq!(
        (
            restarted.icon_theme.as_str(),
            restarted.ffmpeg_path.as_str(),
            restarted.auto_update
        ),
        ("minimal", "/opt/ffmpeg", false)
    );
    filter_settings(cx, &fx, "");
    click(cx, &fx, "settings-nav-appearance");
    assert_rows_span_and_align(
        cx,
        &fx,
        "settings-body",
        &["icon-theme", "background-image"]
            .iter()
            .map(|id| (format!("setting-{id}"), format!("setting-control-{id}")))
            .collect::<Vec<_>>(),
        false,
    );
    click(cx, &fx, "settings-nav-behavior");
    assert_rows_span_and_align(
        cx,
        &fx,
        "settings-body",
        &["auto-update", "ffmpeg-path", "terminal-app"]
            .iter()
            .map(|id| (format!("setting-{id}"), format!("setting-control-{id}")))
            .collect::<Vec<_>>(),
        false,
    );
}

/// The App Icon row (#2316): a click shows the icon on the app and on every
/// window, open or opened later, and it outlives a restart; Reset All brings
/// Sunset back.
#[gpui_kit::test]
fn the_app_icon_row_changes_the_icon_of_every_window(cx: &mut TestAppContext) {
    use explorer_gpui::domain::app_icon::AppIcon;
    use explorer_gpui::ui::app_icon;

    #[derive(Default)]
    struct Shown {
        app: std::cell::RefCell<Vec<AppIcon>>,
        windows: std::cell::RefCell<std::collections::HashMap<u64, AppIcon>>,
    }
    impl app_icon::Host for Shown {
        fn app(&self, icon: AppIcon) {
            self.app.borrow_mut().push(icon);
        }
        fn window(&self, icon: AppIcon, window: &gpui_kit::Window) {
            let id = window.window_handle().window_id().as_u64();
            self.windows.borrow_mut().insert(id, icon);
        }
    }

    let fx = fixture(cx);
    let shown = Rc::new(Shown::default());
    cx.update(|cx| {
        cx.global_mut::<AppState>().app_icon = shown.clone();
        app_icon::follow_setting(cx);
    });
    let first = fx.handle.window_id().as_u64();
    assert_eq!(*shown.app.borrow(), [AppIcon::Sunset], "applied at launch");
    assert_eq!(shown.windows.borrow()[&first], AppIcon::Sunset);

    run(cx, &fx, CommandId::OpenSettings);
    click(cx, &fx, "settings-nav-appearance");
    click(cx, &fx, "setting-app-icon-classic");
    assert_eq!(*shown.app.borrow(), [AppIcon::Sunset, AppIcon::Classic]);
    assert_eq!(shown.windows.borrow()[&first], AppIcon::Classic);
    assert_eq!(settings_file(&fx)["appIcon"], Value::from("classic"));
    assert_eq!(reloaded(&fx).settings.app_icon, "classic");

    let (second, _) = cx
        .update(|cx| {
            ui::open_workspace_window(
                ui::WindowRequest {
                    path: s(&fx.root),
                    ..Default::default()
                },
                cx,
            )
        })
        .expect("a second window");
    let second = second.window_id().as_u64();
    assert_eq!(shown.windows.borrow()[&second], AppIcon::Classic);

    cx.update(AppState::reset_settings);
    cx.run_until_parked();
    assert_eq!(shown.app.borrow().last(), Some(&AppIcon::Sunset));
    assert!(shown
        .windows
        .borrow()
        .values()
        .all(|i| *i == AppIcon::Sunset));
    assert_eq!(settings_file(&fx)["appIcon"], Value::from("sunset"));
}

/// #2353: Sunset was saved as "glint" before its name changed. Such a file
/// still shows it, chosen in its row too.
#[gpui_kit::test]
fn an_app_icon_saved_under_its_old_name_is_still_chosen(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, Some(r#"{"appIcon": "glint"}"#));
    let chosen = cx.read(explorer_gpui::ui::app_icon::chosen);
    assert_eq!(chosen, explorer_gpui::domain::app_icon::AppIcon::Sunset);
    run(cx, &fx, CommandId::OpenSettings);
    click(cx, &fx, "settings-nav-appearance");
    // The chosen icon's name is in the stronger text colour.
    let colour = |cx: &mut TestAppContext, name: &str| {
        cx.update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|t| t.text() == name)
                .map(|t| t.color())
        })
        .unwrap()
        .unwrap_or_else(|| panic!("{name} is shown"))
    };
    let primary = cx.read(|cx| explorer_gpui::ui::theme::hsla(Tokens::get(cx).t.text_primary));
    assert!(common::paint::same(colour(cx, "Sunset"), primary));
    assert!(!common::paint::same(colour(cx, "Classic"), primary));
}

/// The New Pane Layout row decides where New Pane puts the pane (#228):
/// dwindle splits a wide window sideways, Split Down always stacks.
#[gpui_kit::test]
fn the_new_pane_layout_row_places_new_panes(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let second = |cx: &mut TestAppContext| {
        fx.ws.read_with(cx, |ws, _| {
            let rects = ws.workspace().active_tab().root.rects();
            let (_, x, y, _, _) = rects[1];
            (x > 0.01, y > 0.01)
        })
    };
    run(cx, &fx, CommandId::NewPane);
    assert_eq!(
        second(cx),
        (true, false),
        "dwindle: beside, in a wide window"
    );
    run(cx, &fx, CommandId::ClosePane);
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "new pane layout");
    choose(cx, &fx, "default-pane-layout", "down");
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    assert_eq!(settings_file(&fx)["defaultPaneLayout"], Value::from("down"));
    run(cx, &fx, CommandId::NewPane);
    assert_eq!(second(cx), (false, true), "Split Down: below");
}

/// RM-27 (`new-features.spec.ts` "all settings reset"): Reset All Settings
/// asks first (Cancel keeps everything), then returns every setting to its
/// default, in the window and the shared file, keeping custom shortcuts.
#[gpui_kit::test]
fn reset_all_settings_restores_the_defaults_after_confirming(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    filter_settings(cx, &fx, "refresh");
    click(cx, &fx, "setting-toggle-nav-refresh");
    filter_settings(cx, &fx, "Show Hidden Files");
    click(cx, &fx, "setting-toggle-show-hidden");
    filter_settings(cx, &fx, "");
    click(cx, &fx, "settings-nav-appearance");
    choose(cx, &fx, "theme", "dark");
    cx.update(|cx| {
        let mut ov = AppState::get(cx).store.keybindings.clone();
        ov.insert("navigation.goUp".into(), Some("Ctrl+Shift+Y".into()));
        AppState::set_keybindings(cx, ov);
    });
    assert!(names(cx, &fx).contains(&".hidden".to_string()));
    click(cx, &fx, "settings-reset-all");
    assert!(exists(cx, &fx, "confirm-ok"), "asks first");
    click(cx, &fx, "confirm-cancel");
    assert!(
        cx.read(|cx| AppState::get(cx).settings.show_hidden),
        "Cancel keeps it"
    );
    click(cx, &fx, "settings-reset-all");
    click(cx, &fx, "confirm-ok");
    let now = cx.read(|cx| AppState::get(cx).settings.clone());
    let mut defaults = explorer_gpui::domain::settings::Settings::default();
    defaults.sanitize();
    assert_eq!(now, defaults);
    assert!(
        !names(cx, &fx).contains(&".hidden".to_string()),
        "the listing follows"
    );
    assert!(!cx.read(|cx| Tokens::get(cx).t.dark), "back to light");
    let file = settings_file(&fx);
    assert_eq!(file["showHidden"], Value::Bool(false));
    assert_eq!(file["navBarButtons"]["refresh"], Value::Bool(false));
    assert_eq!(reloaded(&fx).settings, defaults, "survives a restart");
    assert_eq!(
        reloaded(&fx).store.keybindings.get("navigation.goUp"),
        Some(&Some("Ctrl+Shift+Y".to_string())),
        "shortcuts are not settings"
    );
    assert_eq!(overlay(cx, &fx), Some("settings"));
}

/// A:032, RM-22: every switch in Settings has a palette command, and each
/// generated toggle flips its setting and persists it.
#[gpui_kit::test]
fn palette_toggles_flip_every_generated_setting(cx: &mut TestAppContext) {
    use explorer_gpui::domain::commands::{setting_toggle, spec};
    let fx = fixture(cx);
    let generated = [
        CommandId::ToggleRowThumbnails,
        CommandId::ToggleTileNames,
        CommandId::ToggleConfirmDelete,
        CommandId::ToggleRecycleBin,
        CommandId::ToggleQuickOpenDebug,
        CommandId::ToggleYaziNavigation,
        CommandId::ToggleAutoEnterSingleSubdir,
        CommandId::ToggleTabTitleGitRoot,
        CommandId::TogglePremiumTheme,
        CommandId::ToggleTerminalFollowsExplorer,
        CommandId::ToggleExplorerFollowsTerminal,
        CommandId::ToggleAutoUpdate,
        CommandId::ToggleOsRecentSources,
    ];
    for id in generated {
        let key = setting_toggle(id).expect("a settings toggle");
        let before = cx.read(|cx| AppState::get(cx).settings.get(key));
        run(cx, &fx, id);
        let after = cx.read(|cx| AppState::get(cx).settings.get(key));
        assert_ne!(before, after, "{} flips its setting", spec(id).label);
        assert_eq!(
            reloaded(&fx).settings.get(key),
            after,
            "{} persists",
            spec(id).label
        );
    }
    // RM-22: Date opened's OS source is reachable from the palette.
    run(cx, &fx, CommandId::CommandPalette);
    type_text(cx, &fx, "os recent files");
    let rows = fx.ws.read_with(cx, |ws, cx| {
        ws.picker()
            .map(|p| p.read(cx).item_labels())
            .unwrap_or_default()
    });
    assert!(
        rows.iter()
            .any(|l| l == "Toggle Use OS Recent Files for Date Opened"),
        "{rows:?}"
    );
}

/// C:3b5f07426: QuickOpen Debug Scores is a Settings switch, and it shows
/// Quick Open's score breakdown.
#[gpui_kit::test]
fn the_quick_open_debug_row_shows_the_score_breakdown(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "quickopen debug");
    click(cx, &fx, "setting-toggle-quick-open-debug");
    assert_eq!(settings_file(&fx)["quickOpenDebug"], Value::Bool(true));
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    keys(cx, &fx, "ctrl-p");
    type_text(cx, &fx, "alpha");
    let lines = texts_in(cx, &fx, "quick-open-debug-0");
    assert!(lines.iter().any(|l| l.starts_with("name:")), "{lines:?}");
}

// ── Keyboard Shortcuts editor ─────────────────────────────────────────────

fn record(cx: &mut TestAppContext, fx: &Fixture, command: &str, chord: bool) {
    let id = if chord {
        format!("kb-chord-{command}")
    } else {
        format!("kb-shortcut-{command}")
    };
    click(cx, fx, &id);
}

fn editor_query(cx: &mut TestAppContext, fx: &Fixture) -> String {
    fx.ws.read_with(cx, |ws, cx| match ws.overlay() {
        Some(Overlay::Settings(v)) => v.read(cx).shortcuts().read(cx).query().to_string(),
        _ => panic!("the keybinding editor is not open"),
    })
}

/// The key `id` has by default, as the shell shows it.
fn default_shortcut(id: CommandId) -> String {
    use explorer_gpui::domain::commands::{shortcut_label, spec};
    shortcut_label(spec(id).shortcut.unwrap())
}

fn shown_shortcut(cx: &mut TestAppContext, fx: &Fixture, command: &str) -> Vec<String> {
    texts_in(cx, fx, &format!("kb-shortcut-{command}"))
}

#[gpui_kit::test]
fn a_rebound_key_runs_the_command_and_the_old_key_no_longer_does(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenKeybindings);
    assert_eq!(overlay(cx, &fx), Some("keybindings"));
    type_text(cx, &fx, "copy");
    assert_eq!(shown_shortcut(cx, &fx, "edit.copy"), ["Ctrl+C"]);
    record(cx, &fx, "edit.copy", false);
    assert_eq!(texts_in(cx, &fx, "kb-status-edit.copy"), ["Press keys..."]);
    keys(cx, &fx, "ctrl-shift-y");
    assert!(!exists(cx, &fx, "kb-status-edit.copy"), "recording ends");
    assert_eq!(shown_shortcut(cx, &fx, "edit.copy"), ["Ctrl+Shift+Y"]);
    assert!(
        exists(cx, &fx, "kb-reset-edit.copy"),
        "customized rows offer Reset"
    );
    assert_eq!(
        overlay(cx, &fx),
        Some("keybindings"),
        "recording did not close"
    );
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    assert_eq!(overlay(cx, &fx), None);

    select_file(cx, &fx, "notes.txt");
    keys(cx, &fx, "ctrl-c");
    assert_eq!(clipboard(cx), None, "the old key no longer copies");
    keys(cx, &fx, "ctrl-shift-y");
    assert_eq!(clipboard(cx), Some(vec![fx.root.join("notes.txt")]));

    // The palette shows the new key.
    run(cx, &fx, CommandId::CommandPalette);
    type_text(cx, &fx, "copy");
    assert!(texts_in(cx, &fx, "picker").contains(&"Ctrl+Shift+Y".to_string()));
    keys(cx, &fx, "escape");

    assert_eq!(kb_file(&fx)["edit.copy"], Value::from("Ctrl+Shift+Y"));
    let restarted = reloaded(&fx);
    assert_eq!(
        restarted.store.keybindings.get("edit.copy"),
        Some(&Some("Ctrl+Shift+Y".to_string())),
        "survives a restart"
    );
}

/// TM-R3: the recorder writes what the WebView's `eventToShortcutString`
/// writes, so one `keybindings` map serves both apps: Cmd (Super on Linux,
/// which the WebView tracks as its meta) records as "Ctrl", Ctrl with it as
/// "Ctrl+Meta", in the order Ctrl, Meta, Shift, Alt. A "Ctrl" binding then
/// fires on exactly one of Ctrl or Cmd, as `matchesShortcut` fires it; a
/// "Ctrl+Meta" one only with both held.
#[gpui_kit::test]
fn a_recorded_cmd_shortcut_persists_as_the_webviews_ctrl_and_fires_on_either(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    let hidden_shown = |cx: &mut TestAppContext| names(cx, &fx).contains(&".hidden".to_string());
    let rebind = |cx: &mut TestAppContext, keystroke: &str| {
        run(cx, &fx, CommandId::OpenKeybindings);
        type_text(cx, &fx, "hidden files");
        record(cx, &fx, "view.toggleHidden", false);
        keys(cx, &fx, keystroke);
        keys(cx, &fx, "escape");
        keys(cx, &fx, "escape");
        assert_eq!(overlay(cx, &fx), None);
    };
    rebind(cx, "cmd-alt-shift-y");
    assert_eq!(
        kb_file(&fx)["view.toggleHidden"],
        Value::from("Ctrl+Shift+Alt+Y")
    );
    assert!(!hidden_shown(cx));
    keys(cx, &fx, "cmd-alt-shift-y");
    assert!(hidden_shown(cx), "Cmd fires the Ctrl binding");
    keys(cx, &fx, "ctrl-alt-shift-y");
    assert!(!hidden_shown(cx), "and so does Ctrl");
    keys(cx, &fx, "ctrl-cmd-alt-shift-y");
    assert!(!hidden_shown(cx), "never both");

    rebind(cx, "ctrl-cmd-u");
    assert_eq!(
        kb_file(&fx)["view.toggleHidden"],
        Value::from("Ctrl+Meta+U")
    );
    keys(cx, &fx, "ctrl-u");
    keys(cx, &fx, "cmd-u");
    assert!(!hidden_shown(cx), "Ctrl+Meta needs both");
    keys(cx, &fx, "ctrl-cmd-u");
    assert!(hidden_shown(cx));
    assert_eq!(
        reloaded(&fx).store.keybindings.get("view.toggleHidden"),
        Some(&Some("Ctrl+Meta+U".to_string())),
        "survives a restart"
    );
}

#[gpui_kit::test]
fn a_conflict_is_reported_and_override_displaces_the_other_command(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenKeybindings);
    type_text(cx, &fx, "copy");
    record(cx, &fx, "edit.copy", false);
    keys(cx, &fx, "ctrl-v");
    assert_eq!(
        texts_in(cx, &fx, "kb-conflict-edit.copy")[0],
        "Conflicts with Paste"
    );
    assert_eq!(
        cx.read(|cx| explorer_gpui::ui::actions::shortcut(cx, CommandId::Copy)),
        Some("ctrl-c".to_string()),
        "nothing changes until Override"
    );
    // Another key after a conflict retries for the same command, and a
    // recorded key never runs the command it is bound to.
    keys(cx, &fx, "ctrl-h");
    assert_eq!(
        texts_in(cx, &fx, "kb-conflict-edit.copy")[0],
        "Conflicts with Toggle Hidden Files"
    );
    assert!(
        !names(cx, &fx).contains(&".hidden".to_string()),
        "Ctrl+H did not run"
    );
    keys(cx, &fx, "ctrl-x");
    assert_eq!(
        texts_in(cx, &fx, "kb-conflict-edit.copy")[0],
        "Conflicts with Cut"
    );
    keys(cx, &fx, "ctrl-v");
    click(cx, &fx, "kb-override-edit.copy");
    assert!(!exists(cx, &fx, "kb-conflict-edit.copy"));
    let (copy, paste) = cx.read(|cx| {
        (
            explorer_gpui::ui::actions::shortcut(cx, CommandId::Copy),
            explorer_gpui::ui::actions::shortcut(cx, CommandId::Paste),
        )
    });
    assert_eq!(copy.as_deref(), Some("ctrl-v"));
    assert_eq!(paste, None, "Paste is unbound");
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    select_file(cx, &fx, "notes.txt");
    keys(cx, &fx, "ctrl-v");
    assert_eq!(
        clipboard(cx),
        Some(vec![fx.root.join("notes.txt")]),
        "Ctrl+V copies now"
    );
    assert_eq!(kb_file(&fx)["edit.paste"], Value::Null);
}

#[gpui_kit::test]
fn escape_cancels_recording_and_reset_restores_defaults(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenKeybindings);
    type_text(cx, &fx, "copy");
    record(cx, &fx, "edit.copy", false);
    keys(cx, &fx, "escape");
    assert!(!exists(cx, &fx, "kb-status-edit.copy"));
    assert_eq!(
        overlay(cx, &fx),
        Some("keybindings"),
        "Escape only cancelled recording"
    );
    assert_eq!(editor_query(cx, &fx), "copy", "and left the search alone");
    assert_eq!(shown_shortcut(cx, &fx, "edit.copy"), ["Ctrl+C"]);

    record(cx, &fx, "edit.copy", false);
    click(cx, &fx, "kb-cancel-edit.copy");
    assert!(!exists(cx, &fx, "kb-status-edit.copy"));

    // (Ctrl+K alone would conflict with the Ctrl+K chords, #2104.)
    record(cx, &fx, "edit.copy", false);
    keys(cx, &fx, "ctrl-shift-k");
    assert_eq!(shown_shortcut(cx, &fx, "edit.copy"), ["Ctrl+Shift+K"]);
    click(cx, &fx, "kb-reset-edit.copy");
    assert_eq!(shown_shortcut(cx, &fx, "edit.copy"), ["Ctrl+C"]);
    assert!(!exists(cx, &fx, "kb-reset-edit.copy"));

    // Both rows match the "copy" filter.
    let other_default = shown_shortcut(cx, &fx, "pane.copyToOther");
    record(cx, &fx, "edit.copy", false);
    keys(cx, &fx, "ctrl-shift-k");
    record(cx, &fx, "pane.copyToOther", false);
    // Ctrl+J is the Jobs Panel's window key: take a free chord.
    keys(cx, &fx, "ctrl-alt-j");
    assert_eq!(shown_shortcut(cx, &fx, "pane.copyToOther"), ["Ctrl+Alt+J"]);
    click(cx, &fx, "kb-reset-all");
    assert_eq!(shown_shortcut(cx, &fx, "edit.copy"), ["Ctrl+C"]);
    assert_eq!(shown_shortcut(cx, &fx, "pane.copyToOther"), other_default);
    assert!(reloaded(&fx).store.keybindings.is_empty());
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    select_file(cx, &fx, "notes.txt");
    keys(cx, &fx, "ctrl-c");
    assert!(clipboard(cx).is_some(), "the default key works again");
}

#[gpui_kit::test]
fn a_recorded_chord_runs_after_both_keys(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenKeybindings);
    type_text(cx, &fx, "hidden");
    record(cx, &fx, "view.toggleHidden", true);
    assert_eq!(
        texts_in(cx, &fx, "kb-status-view.toggleHidden"),
        ["Press first key\u{2026}"]
    );
    keys(cx, &fx, "alt-k");
    assert_eq!(
        texts_in(cx, &fx, "kb-status-view.toggleHidden"),
        ["Alt+K \u{2014} Press second key\u{2026}"]
    );
    keys(cx, &fx, "h");
    assert_eq!(shown_shortcut(cx, &fx, "view.toggleHidden"), ["Alt+K H"]);
    assert_eq!(
        editor_query(cx, &fx),
        "hidden",
        "recorded keys stay out of the search"
    );
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    keys(cx, &fx, "ctrl-h");
    assert!(
        !names(cx, &fx).contains(&".hidden".to_string()),
        "Ctrl+H was replaced"
    );
    keys(cx, &fx, "alt-k h");
    assert!(
        names(cx, &fx).contains(&".hidden".to_string()),
        "the chord toggles"
    );
}

#[gpui_kit::test]
fn a_bare_key_binding_leaves_text_fields_typing(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenKeybindings);
    type_text(cx, &fx, "hidden");
    record(cx, &fx, "view.toggleHidden", false);
    keys(cx, &fx, "h");
    assert_eq!(shown_shortcut(cx, &fx, "view.toggleHidden"), ["H"]);
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    // In the address bar, H types.
    keys(cx, &fx, "ctrl-l");
    keys(cx, &fx, "h");
    assert!(
        !names(cx, &fx).contains(&".hidden".to_string()),
        "H typed, not toggled"
    );
    keys(cx, &fx, "escape");
    // In the file list, H runs the command.
    select_file(cx, &fx, "notes.txt");
    keys(cx, &fx, "h");
    assert!(
        names(cx, &fx).contains(&".hidden".to_string()),
        "H toggles in the list"
    );
}

#[gpui_kit::test]
fn the_editor_search_filters_and_reports_no_results(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenKeybindings);
    assert!(exists(cx, &fx, "kb-row-file.newFolder"));
    type_text(cx, &fx, "copy");
    assert!(exists(cx, &fx, "kb-row-edit.copy"));
    assert!(!exists(cx, &fx, "kb-row-file.newFolder"));
    keys(cx, &fx, "escape");
    assert!(
        exists(cx, &fx, "kb-row-file.newFolder"),
        "Escape cleared the search"
    );
    type_text(cx, &fx, "xyznonexistent123");
    assert_eq!(texts_in(cx, &fx, "kb-no-results"), ["No shortcuts found"]);
}

/// PIX-3(q): `.keybindings-list { overflow-y: auto }` lays its rows out
/// beside the bar once the list overflows, so every chip sits 8px left of
/// where an unguttered list put it (`placeholder-keybindings`, run 6); a
/// search that leaves a few rows has no bar and no gutter.
#[gpui_kit::test]
fn the_shortcut_list_keeps_its_rows_clear_of_the_thin_bar(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenKeybindings);
    let right = |cx: &mut TestAppContext| {
        let list = bounds(cx, &fx, "kb-list").expect("list");
        let row = bounds(cx, &fx, "kb-row-file.newFolder").expect("row");
        (list.right() - row.right(), list)
    };
    let (gap, list) = right(cx);
    assert!(
        (gap - px(8.)).abs() < px(0.5),
        "8px gutter: {gap:?} in {list:?}"
    );
    type_text(cx, &fx, "new folder");
    let (gap, list) = right(cx);
    assert!(
        gap.abs() < px(0.5),
        "no bar, no gutter: {gap:?} in {list:?}"
    );
}

#[gpui_kit::test]
fn settings_links_to_the_editor_and_editor_rows_align(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "keyboard");
    click(cx, &fx, "settings-nav-shortcuts");
    assert_eq!(overlay(cx, &fx), Some("keybindings"));
    assert!(exists(cx, &fx, "settings-sidebar"), "in the same menu");
    let rows: Vec<(String, String)> = [
        "navigation.focusAddressBar",
        "navigation.goBack",
        "navigation.goForward",
        "navigation.goUp",
    ]
    .iter()
    .map(|k| (format!("kb-row-{k}"), format!("kb-controls-{k}")))
    .collect();
    assert_rows_span_and_align(cx, &fx, "kb-list", &rows, true);
}

/// #2323: Keyboard Shortcuts is a section of Settings like any other. The
/// keyboard follows the section: its search takes typing, the filter does
/// again on another section, and leaving ends a recording.
#[gpui_kit::test]
fn the_keyboard_follows_the_section_into_the_shortcuts_and_out(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let filter = |cx: &mut TestAppContext| {
        fx.ws.read_with(cx, |ws, cx| match ws.overlay() {
            Some(Overlay::Settings(v)) => v.read(cx).query().to_string(),
            _ => panic!("Settings is not open"),
        })
    };
    run(cx, &fx, CommandId::OpenSettings);
    click(cx, &fx, "settings-nav-shortcuts");
    type_text(cx, &fx, "copy");
    assert_eq!(editor_query(cx, &fx), "copy");
    assert_eq!(filter(cx), "");

    record(cx, &fx, "edit.copy", false);
    assert!(exists(cx, &fx, "kb-status-edit.copy"), "recording");
    click(cx, &fx, "settings-nav-appearance");
    assert!(!exists(cx, &fx, "keybindings"));
    type_text(cx, &fx, "zoom");
    assert_eq!(filter(cx), "zoom", "typing filters, and is not recorded");
    assert_eq!(kb_file(&fx), serde_json::json!({}));

    // One Escape clears the filter, the next closes Settings.
    keys(cx, &fx, "escape");
    assert_eq!(overlay(cx, &fx), Some("settings"));
    keys(cx, &fx, "escape");
    assert_eq!(overlay(cx, &fx), None);
}

// ── Cheatsheet ────────────────────────────────────────────────────────────

#[gpui_kit::test]
fn ctrl_slash_opens_the_cheatsheet_with_live_bindings(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-/");
    assert_eq!(overlay(cx, &fx), Some("cheatsheet"));
    let texts = texts_in(cx, &fx, "cheatsheet");
    for expected in ["Edit", "Copy", "Ctrl+C", "Settings", "Ctrl+,", "Ctrl+\\"] {
        assert!(
            texts.contains(&expected.to_string()),
            "{expected} in {texts:?}"
        );
    }
    assert!(
        !texts.iter().any(|t| t.starts_with("Git Graph:")),
        "graph-only commands stay out without a graph"
    );
    keys(cx, &fx, "escape");
    assert_eq!(overlay(cx, &fx), None);

    // A rebinding shows up the next time.
    run(cx, &fx, CommandId::OpenKeybindings);
    type_text(cx, &fx, "copy");
    record(cx, &fx, "edit.copy", false);
    keys(cx, &fx, "ctrl-shift-y");
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    run(cx, &fx, CommandId::ShortcutCheatsheet);
    let texts = texts_in(cx, &fx, "cheatsheet");
    assert!(texts.contains(&"Ctrl+Shift+Y".to_string()));
    assert!(!texts.contains(&"Ctrl+C".to_string()));
    click(cx, &fx, "cheatsheet-edit");
    assert_eq!(overlay(cx, &fx), Some("keybindings"));
}

fn sidebar_shown(cx: &mut TestAppContext) -> bool {
    cx.read(|cx| AppState::get(cx).settings.show_sidebar)
}

fn miller_layers(cx: &mut TestAppContext, fx: &Fixture) -> u8 {
    fx.ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).miller_layers(cx))
}

fn picker_kind(cx: &mut TestAppContext, fx: &Fixture) -> Option<ui::picker::PickerKind> {
    fx.ws
        .read_with(cx, |ws, cx| ws.picker().map(|p| p.read(cx).kind))
}

fn theme_picker_open(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    fx.ws.read_with(cx, |ws, _| ws.theme_picker().is_some())
}

/// DEVSYNC-1 (#2105, `keybindings-default-migration.test.ts` "gives a
/// fresh install the new defaults", `command-definitions.test.ts`): on a
/// fresh profile at 100% zoom, VSCode's shortcuts run the panel commands,
/// the two Ctrl+K chords included (from a text field too, as the WebView's
/// bound Ctrl keys pass through fields), and the cheatsheet lists them.
#[gpui_kit::test]
fn a_fresh_profile_runs_the_vscode_default_shortcuts(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    assert_eq!(cx.read(|cx| AppState::get(cx).settings.zoom_level), 100.);

    keys(cx, &fx, "ctrl-k ctrl-s");
    assert_eq!(overlay(cx, &fx), Some("keybindings"), "Ctrl+K Ctrl+S");
    keys(cx, &fx, "escape");
    assert_eq!(overlay(cx, &fx), None);

    keys(cx, &fx, "ctrl-k ctrl-t");
    assert!(theme_picker_open(cx, &fx), "Ctrl+K Ctrl+T");
    keys(cx, &fx, "escape");
    assert!(!theme_picker_open(cx, &fx));

    keys(cx, &fx, "ctrl-r");
    assert_eq!(
        picker_kind(cx, &fx),
        Some(ui::picker::PickerKind::QuickOpen),
        "Ctrl+R"
    );
    keys(cx, &fx, "escape");
    assert_eq!(picker_kind(cx, &fx), None);

    assert!(sidebar_shown(cx));
    keys(cx, &fx, "ctrl-b");
    assert!(!sidebar_shown(cx), "Ctrl+B");
    keys(cx, &fx, "ctrl-b");
    assert!(sidebar_shown(cx));

    let layers = miller_layers(cx, &fx);
    keys(cx, &fx, "ctrl-shift-e");
    assert_ne!(miller_layers(cx, &fx), layers, "Ctrl+Shift+E");
    keys(cx, &fx, "ctrl-shift-e");
    assert_eq!(miller_layers(cx, &fx), layers);

    assert!(!exists(cx, &fx, "scm-panel"));
    keys(cx, &fx, "ctrl-shift-g");
    assert!(exists(cx, &fx, "scm-panel"), "Ctrl+Shift+G");
    keys(cx, &fx, "ctrl-shift-g");
    assert!(!exists(cx, &fx, "scm-panel"));

    // The old chords are free: Alt+M B toggles nothing.
    keys(cx, &fx, "alt-m b");
    assert!(sidebar_shown(cx), "Alt+M B is no longer bound");

    // From the filter field, the chord still runs and nothing is typed.
    keys(cx, &fx, "ctrl-f");
    keys(cx, &fx, "ctrl-k ctrl-s");
    assert_eq!(overlay(cx, &fx), Some("keybindings"), "from a text field");
    keys(cx, &fx, "escape");
    let filter = fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).state.filter().to_string()
    });
    assert_eq!(filter, "");

    keys(cx, &fx, "ctrl-/");
    let texts = texts_in(cx, &fx, "cheatsheet");
    for expected in [
        "Ctrl+B",
        "Ctrl+K Ctrl+S",
        "Ctrl+K Ctrl+T",
        "Ctrl+R",
        "Ctrl+Shift+G",
        "Ctrl+Shift+E",
        "Ctrl+`",
    ] {
        assert!(
            texts.contains(&expected.to_string()),
            "{expected} in {texts:?}"
        );
    }
    assert!(!texts.iter().any(|t| t.starts_with("Alt+M B")), "{texts:?}");
}

/// DEVSYNC-1 (`keybindings-default-migration.test.ts` "keeps an existing
/// install on the keys it learned", "pins once"): a profile a pre-#2105
/// shell wrote keeps the old chords in the window, the ledger writes the
/// WebView's pinned overrides and stamp once, and Reset to Default in the
/// editor adopts the new key for good.
#[gpui_kit::test]
fn a_pre_2105_profile_keeps_its_chords_until_reset(cx: &mut TestAppContext) {
    let fx = fixture_prepared(cx, None, |base| {
        fs::write(
            store_path(&base.join("config")),
            r#"{"bookmarks":[],"keybindings":{}}"#,
        )
        .unwrap();
    });
    let pinned = serde_json::json!({
        "view.toggleSidebar": "Alt+M B",
        "general.openTerminal": "Alt+M T",
        "view.toggleScmPanel": "Alt+M G",
        "view.toggleMillerColumns": "Alt+M E",
        "general.openKeybindings": null,
        "view.switchTheme": null,
        "recent.openRecent": null,
    });
    // KEYS-R1: the pins go to `keybindings.json`, stamped.
    assert_eq!(kb_file(&fx), pinned);
    let file: Value =
        serde_json::from_slice(&fs::read(fx.config.join("keybindings.json")).unwrap()).unwrap();
    assert_eq!(file["$version"], Value::from(1));

    keys(cx, &fx, "ctrl-b");
    assert!(sidebar_shown(cx), "Ctrl+B is not bound here");
    keys(cx, &fx, "alt-m b");
    assert!(!sidebar_shown(cx), "Alt+M B still toggles the sidebar");
    keys(cx, &fx, "alt-m b");
    keys(cx, &fx, "ctrl-k ctrl-s");
    assert_eq!(overlay(cx, &fx), None, "Keyboard Shortcuts has no key");
    keys(cx, &fx, "ctrl-r");
    assert_eq!(picker_kind(cx, &fx), None, "Open Recent has no key");

    run(cx, &fx, CommandId::OpenKeybindings);
    type_text(cx, &fx, "Toggle Sidebar");
    assert_eq!(shown_shortcut(cx, &fx, "view.toggleSidebar"), ["Alt+M B"]);
    click(cx, &fx, "kb-reset-view.toggleSidebar");
    assert_eq!(shown_shortcut(cx, &fx, "view.toggleSidebar"), ["Ctrl+B"]);
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    assert_eq!(overlay(cx, &fx), None);
    keys(cx, &fx, "ctrl-b");
    assert!(!sidebar_shown(cx), "Ctrl+B after Reset");

    // A restart neither pins again nor loses the other pins.
    let restarted = reloaded(&fx);
    assert_eq!(restarted.store.keybindings.get("view.toggleSidebar"), None);
    assert_eq!(
        restarted.store.keybindings.get("general.openTerminal"),
        Some(&Some("Alt+M T".to_string()))
    );
}

/// The cheatsheet as the WebView actually draws it (parity report):
/// `.cheatsheet { max-height: 80vh }` under the app's CSS zoom resolves to
/// 80% of the window *times the zoom*, so at 140% in a 900px window the
/// 480px card is 1008px tall, centred, and runs past the top and bottom:
/// the title sits above the window and the groups fill it, a full-height
/// sheet. At 100% the card is 80% of the window, title and all.
#[gpui_kit::test]
fn the_cheatsheet_is_80vh_times_the_zoom_and_centred(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for (zoom, height) in [(100u32, 0.8 * 900.), (140, 0.8 * 900. * 1.4)] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        settle(cx, &fx);
        run(cx, &fx, CommandId::ShortcutCheatsheet);
        let card = bounds(cx, &fx, "cheatsheet").expect("card");
        let scale = zoom as f32 / 100.;
        assert!(
            (card.size.width - px(480. * scale)).abs() < px(1.),
            "{zoom}%: 480px wide: {card:?}"
        );
        assert!(
            (card.size.height - px(height)).abs() < px(1.),
            "{zoom}%: {height}px tall: {card:?}"
        );
        assert!(
            (card.center().y - px(450.)).abs() < px(1.)
                && (card.center().x - px(600.)).abs() < px(1.),
            "{zoom}%: centred in the 1200x900 window: {card:?}"
        );
        // Layout invariants: rows inside their column and the card, none
        // overlapping, every label inside its row.
        use common::layout::{self, Axis, Rect, Role};
        let surface = cx
            .update_window(fx.handle, |_, w, _| {
                layout::collect(
                    w,
                    "cheatsheet",
                    &["cheatsheet"],
                    Rect::of(card),
                    Axis::Y,
                    |id| {
                        if id.starts_with("cheat-column-") {
                            Some(Role::Container)
                        } else if id.starts_with("cheat-") && !id.starts_with("cheat-group-") {
                            Some(Role::Item)
                        } else {
                            None
                        }
                    },
                )
            })
            .unwrap();
        assert!(surface.nodes.len() > 10, "{:?}", surface.nodes.len());
        layout::assert_clean(&surface, &format!("cheatsheet at {zoom}%"));
        keys(cx, &fx, "escape");
    }
}

#[gpui_kit::test]
fn cheatsheet_rows_span_their_group(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ShortcutCheatsheet);
    let groups: Vec<String> = (0..3).map(|i| format!("cheat-group-{i}")).collect();
    for g in &groups {
        let Some(gb) = bounds(cx, &fx, g) else {
            continue;
        };
        let label = texts_in(cx, &fx, g)[0].clone();
        let row = bounds(cx, &fx, &format!("cheat-{label}-0")).expect("first row");
        assert!(
            (row.size.width - gb.size.width).abs() < px(1.),
            "{g}: row {:?} spans group {:?}",
            row.size.width,
            gb.size.width
        );
    }
    // The WebView's `.modal-card` caps the sheet at 480px, which leaves one
    // 250px column: groups stack in a single scrolling column.
    let card = bounds(cx, &fx, "cheatsheet").expect("card");
    assert!((card.size.width - px(480.)).abs() < px(1.), "{card:?}");
    let columns: Vec<Bounds<Pixels>> = (0..4)
        .filter_map(|i| bounds(cx, &fx, &format!("cheat-column-{i}")))
        .collect();
    assert_eq!(columns.len(), 1, "one column");
    // `li`: 3px padding around the 11px kbd chip (16.5px line, 1px padding
    // and border each side): a 26.5px pitch.
    let label = texts_in(cx, &fx, "cheat-group-0")[0].clone();
    let rows: Vec<Bounds<Pixels>> = (0..3)
        .filter_map(|i| bounds(cx, &fx, &format!("cheat-{label}-{i}")))
        .collect();
    assert!(rows.len() >= 2, "{rows:?}");
    for pair in rows.windows(2) {
        let pitch = pair[1].top() - pair[0].top();
        assert!((pitch - px(26.5)).abs() <= px(0.25), "pitch {pitch:?}");
    }
    // The sheet overflows its 80vh card, so `overflow: auto` takes the 8px
    // scrollbar gutter from the column (PIX-2(i)): the chips sit 8px left of
    // where an unguttered sheet put them.
    assert!(
        (columns[0].size.width - (card.size.width - px(50. + 8.))).abs() < px(1.),
        "the column spans the card inside 24px padding, the 1px stroke and the 8px gutter: \
         {columns:?}"
    );
}

/// PIX-2(i) (`cheatsheet`, run 6): `li` padding is `3px` unrounded, so over
/// many rows the pitch holds the WebView's 36.3px at 140% instead of
/// drifting 0.4px a row (8px by `New Tab`).
#[gpui_kit::test]
fn cheatsheet_rows_hold_their_fractional_pitch_over_many_rows(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, Some(r#"{"zoomLevel": 140}"#));
    run(cx, &fx, CommandId::ShortcutCheatsheet);
    let label = texts_in(cx, &fx, "cheat-group-0")[0].clone();
    let rows: Vec<Bounds<Pixels>> = (0..40)
        .map_while(|i| bounds(cx, &fx, &format!("cheat-{label}-{i}")))
        .collect();
    assert!(rows.len() >= 6, "{} rows", rows.len());
    let span = f32::from(rows[rows.len() - 1].top() - rows[0].top());
    let pitch = span / (rows.len() - 1) as f32;
    assert!((pitch - 36.3).abs() <= 0.1, "pitch {pitch} (WebView 36.3)");
}

/// PIX-2(i): at 140% the WebView's rows step 36.3px (parity
/// `cheatsheet`, run 2026-12-13-143452: kbd borders y60-87, 96-123, Copy to
/// Undo 217px over six rows). The kbd chip is its two 1px borders, snapped
/// to device pixels, round 18.5 zoomed px (1px padding each side and the
/// li's inherited 16.5px line), and the li adds 3px either side: 2 + 25.9
/// + 8.4. GPUI rounded the chip's 1.4px padding to 1px: rows stepped 35.
#[gpui_kit::test]
fn cheatsheet_rows_step_as_the_webviews_at_140_percent(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, Some(r#"{"zoomLevel": 140}"#));
    run(cx, &fx, CommandId::ShortcutCheatsheet);
    let label = texts_in(cx, &fx, "cheat-group-0")[0].clone();
    let rows: Vec<Bounds<Pixels>> = (0..6)
        .filter_map(|i| bounds(cx, &fx, &format!("cheat-{label}-{i}")))
        .collect();
    assert!(rows.len() >= 4, "{rows:?}");
    let span = f32::from(rows[rows.len() - 1].top() - rows[0].top());
    let pitch = span / (rows.len() - 1) as f32;
    assert!((pitch - 36.3).abs() <= 0.35, "pitch {pitch} (WebView 36.3)");
    for r in &rows {
        assert!(
            f32::from(r.size.height) >= 36. - 0.01,
            "a row is at least the WebView's 36px: {r:?}"
        );
    }
    use common::layout::{Axis, Rect, Role};
    let surface = cx
        .update_window(fx.handle, |_, w, cx| {
            w.render_frame(cx);
            let vp = w.viewport_size();
            let content = Rect::new(0., 0., f32::from(vp.width), f32::from(vp.height));
            common::layout::collect(w, "cheatsheet", &["cheatsheet"], content, Axis::Y, |id| {
                if id == "cheatsheet" {
                    Some(Role::Clip)
                } else if id.starts_with("cheat-column-") || id.starts_with("cheat-group-") {
                    Some(Role::Container)
                } else if id.starts_with("cheat-") {
                    Some(Role::Item)
                } else {
                    None
                }
            })
        })
        .unwrap();
    assert!(surface.nodes.len() >= 8, "the sheet was observed");
    common::layout::assert_clean(&surface, "cheatsheet at 140%");
}

/// A layout that cannot load says why and that Default stands in; "Reset to
/// Default" saves Default (`LayoutThemeSetting.svelte`, layout-themes.spec).
#[gpui_kit::test]
fn a_missing_layout_explains_its_fallback_and_resets_to_default(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, Some(r#"{"layoutTheme": "gone.css"}"#));
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "layout");
    let row = bounds(cx, &fx, "setting-layout").expect("the Layout row");
    let text = texts_in(cx, &fx, "setting-layout").join(" ");
    assert!(
        text.contains("Using Default") && text.contains("gone.css"),
        "the fallback reason: {text}"
    );
    let reset = bounds(cx, &fx, "setting-layout-reset").expect("Reset to Default");
    assert!(
        reset.left() >= row.left() && reset.right() <= row.right(),
        "the button stays in its row: {reset:?} in {row:?}"
    );
    click(cx, &fx, "setting-layout-reset");
    assert_eq!(settings_file(&fx)["layoutTheme"], Value::from("default"));
}

/// PIX-2(q), PX-S1 (`LayoutThemeSetting.svelte`): the Layout row always
/// shows "Open folder" and "Reset to Default" in a line under its control,
/// right-aligned 6px below it; Reset is disabled on Default; Open folder
/// creates the layouts folder, closes Settings and goes there.
#[gpui_kit::test]
fn the_layout_row_offers_open_folder_and_reset_under_its_control(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "layout");
    let row = bounds(cx, &fx, "setting-layout").expect("the Layout row");
    let control = bounds(cx, &fx, "setting-control-layout").expect("its control");
    let open = bounds(cx, &fx, "setting-layout-open-folder").expect("Open folder");
    let reset = bounds(cx, &fx, "setting-layout-reset").expect("Reset to Default");
    assert!(open.right() < reset.left(), "{open:?} then {reset:?}");
    assert_eq!(reset.right(), control.right(), "right-aligned");
    assert!(reset.right() <= row.right(), "{reset:?} in {row:?}");
    let picker = bounds(cx, &fx, "setting-select-layout").expect("the picker");
    assert_eq!(open.top() - picker.bottom(), px(6.), "6px under the picker");
    click(cx, &fx, "setting-layout-reset");
    assert!(
        settings_file_or_empty(&fx).get("layoutTheme").is_none(),
        "disabled on Default"
    );
    click(cx, &fx, "setting-layout-open-folder");
    let layouts = fx.config.join("layouts");
    assert!(layouts.is_dir(), "the folder was made");
    assert!(!exists(cx, &fx, "setting-layout"), "Settings closed");
    let at = fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).state.path().to_string()
    });
    assert_eq!(at, s(&layouts));
}

/// PX-S1 (`LayoutThemeSetting.svelte` `.layout-action`): the Layout row's
/// actions are 11px captions at normal weight on the page's 1.5 line, `4px
/// 10px` padding, so each is 26.5px tall and the control column (the 30px
/// picker, 6px, the actions) 62.5px, as headless WebKit lays it out. Run
/// 2026-12-14-041742 (settings-terminal-shortcuts, 140%): the shell's
/// buttons were 12px medium, 39 device px tall against 37, "Open folder"
/// 124 px wide against 115.
#[gpui_kit::test]
fn the_layout_rows_actions_are_webkits_caption_buttons(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "layout");
    let row = bounds(cx, &fx, "setting-layout").expect("the Layout row");
    let control = bounds(cx, &fx, "setting-control-layout").expect("its control");
    let picker = bounds(cx, &fx, "setting-select-layout").expect("the picker");
    // Design px round to whole pixels (`Tokens::px`).
    let near = |a: Pixels, b: f32| (f32::from(a) - b).abs() <= 0.5;
    assert!(near(picker.size.height, 30.), "{picker:?}");
    assert!(near(control.size.height, 62.5), "{control:?}");
    assert!(control.bottom() <= row.bottom(), "{control:?} in {row:?}");
    for id in ["setting-layout-open-folder", "setting-layout-reset"] {
        let b = bounds(cx, &fx, id).expect(id);
        assert!(near(b.size.height, 26.5), "{id}: {b:?}");
        let want = ElementId::from(SharedString::from(id));
        let label = cx
            .update_window(fx.handle, |_, w, _| {
                gpui_kit::base::test_support::texts(w)
                    .into_iter()
                    .find(|t| t.path().contains(&want))
                    .expect("its label")
            })
            .unwrap();
        assert_eq!(f32::from(label.font_size()), 11., "{id}");
        assert_eq!(label.font_weight(), gpui_kit::FontWeight::NORMAL, "{id}");
    }
}

/// LB:settings-toggle-styling (`settings-toggle-styling.spec.ts`): the
/// Premium Theme Effects row's switch is a complete 44x24 track with an
/// 18px knob 2px inside its border, which moves 20px to the right and
/// changes colour when turned on; the choice is saved.
#[gpui_kit::test]
fn the_premium_theme_switch_is_a_complete_switch_that_slides_on(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    filter_settings(cx, &fx, "Premium Theme Effects");
    let track = bounds(cx, &fx, "setting-toggle-premium-theme").expect("the switch");
    let off = bounds(cx, &fx, "setting-toggle-premium-theme-knob").expect("its knob");
    assert_eq!((track.size.width, track.size.height), (px(44.), px(24.)));
    assert_eq!((off.size.width, off.size.height), (px(18.), px(18.)));
    // 1px border, then the WebView's 2px inset.
    assert_eq!(off.origin.y - track.origin.y, px(3.));
    assert_eq!(off.origin.x - track.origin.x, px(3.));
    click(cx, &fx, "setting-toggle-premium-theme");
    assert_eq!(settings_file(&fx)["premiumTheme"], Value::from(true));
    let on = bounds(cx, &fx, "setting-toggle-premium-theme-knob").expect("its knob");
    assert_eq!(on.origin.x - off.origin.x, px(20.), "the knob slides right");
    assert_eq!((on.size.width, on.size.height), (px(18.), px(18.)));
}

/// AUD-7b (`SettingToggle.svelte:36-57`, `--transition-fast`): turning a
/// switch on slides its knob and blends the track to the accent over 80ms;
/// the knob's colour changes at once.
#[gpui_kit::test]
fn a_switch_slides_and_blends_as_it_turns_on(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    filter_settings(cx, &fx, "Premium Theme Effects");
    cx.update(|cx| cx.set_reduce_motion(false));
    // Past the card's 150ms entrance (RN-10), which the clock has not run.
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    let id = "setting-toggle-premium-theme";
    // The knob's offset in the track and the track's fill, `ms` later.
    let at = |cx: &mut TestAppContext, ms: u64| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        cx.update_window(fx.handle, |_, w, cx| {
            w.render_frame(cx);
            let track = w.find(id).bounds();
            let knob = w.find(format!("{id}-knob")).bounds();
            let scale = w.scale_factor();
            let fill = w
                .painted_quads()
                .into_iter()
                .find(|q| {
                    (q.bounds.origin.x.0 / scale - f32::from(track.origin.x)).abs() < 0.5
                        && (q.bounds.size.width.0 / scale - 44.).abs() < 0.5
                })
                .and_then(|q| q.background.as_solid())
                .expect("the track's fill");
            (f32::from(knob.origin.x - track.origin.x), fill)
        })
        .unwrap()
    };
    let (off_x, off_fill) = at(cx, 0);
    click(cx, &fx, id);
    let (start_x, start_fill) = at(cx, 0);
    let (mid_x, mid_fill) = at(cx, 40);
    let (end_x, end_fill) = at(cx, 200);
    assert_eq!(
        (start_x, start_fill),
        (off_x, off_fill),
        "it starts where it was"
    );
    assert!(
        mid_x > off_x + 5. && mid_x < off_x + 19.5,
        "sliding: {mid_x}"
    );
    assert_eq!(end_x, off_x + 20.);
    assert!(
        mid_fill != off_fill && mid_fill != end_fill,
        "blending: {mid_fill:?}"
    );
    assert_ne!(end_fill, off_fill);
}

/// LB:separate-shortcut-settings, LB:custom-chord-recording
/// (`separate-shortcut-settings.spec.ts` "export, import and reset",
/// `custom-chord-recording.spec.ts` "exported binding swaps import after
/// Reset All"): Export saves the overrides as the WebView's JSON, Import
/// restores them after a reset and reports what it applied or skipped,
/// and a broken file changes nothing.
#[gpui_kit::test]
fn export_and_import_round_trip_bindings_and_report_skipped_entries(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenKeybindings);
    type_text(cx, &fx, "Go Up");
    record(cx, &fx, "navigation.goUp", false);
    keys(cx, &fx, "ctrl-shift-y");
    assert_eq!(shown_shortcut(cx, &fx, "navigation.goUp"), ["Ctrl+Shift+Y"]);
    let exported = fx.config.with_file_name("exported.json");
    click(cx, &fx, "kb-export");
    let target = exported.clone();
    cx.simulate_new_path_selection(move |_| Some(target));
    settle(cx, &fx);
    let file: Value = serde_json::from_str(&fs::read_to_string(&exported).unwrap()).unwrap();
    // #2176: the export is `keybindings.json`'s document, stamp included.
    assert_eq!(
        file,
        serde_json::json!({"$version": 1, "navigation.goUp": "Ctrl+Shift+Y"})
    );

    click(cx, &fx, "kb-reset-navigation.goUp");
    // As the WebView shows it (`formatShortcut`: arrows as glyphs).
    assert_eq!(
        shown_shortcut(cx, &fx, "navigation.goUp"),
        [default_shortcut(CommandId::GoUp)]
    );
    let import = |cx: &mut TestAppContext, path: PathBuf| {
        click(cx, &fx, "kb-import");
        assert!(cx.did_prompt_for_paths(), "the picker opened");
        cx.simulate_path_prompt_response(move |_| Some(vec![path]));
        settle(cx, &fx);
    };
    import(cx, exported.clone());
    assert_eq!(
        texts_in(cx, &fx, "kb-import-status"),
        ["Imported 1 shortcuts"]
    );
    assert_eq!(shown_shortcut(cx, &fx, "navigation.goUp"), ["Ctrl+Shift+Y"]);
    assert_eq!(kb_file(&fx)["navigation.goUp"], Value::from("Ctrl+Shift+Y"));

    // Swapped defaults import after Reset All without a conflict between
    // the two halves; an unknown id is reported, not applied.
    click(cx, &fx, "kb-reset-all");
    let swap = fx.config.with_file_name("swap.json");
    fs::write(
        &swap,
        r#"{"navigation.goUp": "Alt+M B", "view.toggleSidebar": "Alt+Up", "no.such": "Ctrl+Q"}"#,
    )
    .unwrap();
    import(cx, swap);
    assert_eq!(
        texts_in(cx, &fx, "kb-import-status"),
        ["Imported 2 shortcuts; skipped invalid entries: no.such"]
    );
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    assert_eq!(overlay(cx, &fx), None);
    let sidebar = |cx: &mut TestAppContext| cx.read(|cx| AppState::get(cx).settings.show_sidebar);
    let before = sidebar(cx);
    keys(cx, &fx, "alt-up");
    assert_ne!(sidebar(cx), before, "Alt+Up now toggles the sidebar");

    // A file that is not JSON changes nothing.
    run(cx, &fx, CommandId::OpenKeybindings);
    let broken = fx.config.with_file_name("broken.json");
    fs::write(&broken, "{ not json").unwrap();
    let saved = kb_file(&fx).clone();
    import(cx, broken);
    assert_eq!(
        texts_in(cx, &fx, "kb-import-status"),
        ["Import failed: file is not valid JSON"]
    );
    assert_eq!(kb_file(&fx), saved);
}

/// LB:custom-chord-recording (`custom-chord-recording.spec.ts` "recorder
/// timeout, outside focus, and window blur retire unfinished edits"): a
/// chord's second key has 1.5 s; a click outside the recording row and
/// leaving the window also cancel, and nothing is saved.
#[gpui_kit::test]
fn an_unfinished_chord_times_out_and_outside_clicks_or_blur_cancel_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    run(cx, &fx, CommandId::OpenKeybindings);
    type_text(cx, &fx, "Go Up");
    let recording = |cx: &mut TestAppContext| exists(cx, &fx, "kb-status-navigation.goUp");

    record(cx, &fx, "navigation.goUp", true);
    keys(cx, &fx, "alt-m");
    assert_eq!(
        texts_in(cx, &fx, "kb-status-navigation.goUp"),
        ["Alt+M \u{2014} Press second key\u{2026}"]
    );
    cx.executor().advance_clock(Duration::from_millis(1400));
    settle(cx, &fx);
    assert!(recording(cx), "still waiting before 1.5 s");
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(!recording(cx), "the chord timed out");
    assert_eq!(
        texts_in(cx, &fx, "kb-recording-status"),
        ["Chord recording timed out. Try again."]
    );
    // The next key is typing again, not a recording.
    assert_eq!(editor_query(cx, &fx), "Go Up");

    record(cx, &fx, "navigation.goUp", true);
    assert!(
        !exists(cx, &fx, "kb-recording-status"),
        "a new recording clears it"
    );
    keys(cx, &fx, "alt-m");
    click(cx, &fx, "kb-search");
    assert!(!recording(cx), "a click outside the row cancels");
    cx.executor().advance_clock(Duration::from_millis(2000));
    settle(cx, &fx);
    assert!(
        !exists(cx, &fx, "kb-recording-status"),
        "a cancelled chord never times out"
    );

    record(cx, &fx, "navigation.goUp", true);
    keys(cx, &fx, "alt-m");
    VisualTestContext::from_window(fx.handle, cx).deactivate_window();
    settle(cx, &fx);
    assert!(!recording(cx), "leaving the window cancels");
    assert_eq!(kb_file(&fx), serde_json::json!({}));
}

/// LB:separate-shortcut-settings (`separate-shortcut-settings.spec.ts`
/// "dedicated editor stays keyboard accessible in a small window"): at
/// 640x480 and 150% zoom the editor and Settings each fit the window with
/// their close buttons showing, open with the search taking keys, and
/// Settings' link and the cheatsheet's both open the editor.
#[gpui_kit::test]
fn the_editor_and_settings_fit_a_small_zoomed_window(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, Some(r#"{"zoomLevel": 150}"#));
    VisualTestContext::from_window(fx.handle, cx).simulate_resize(size(px(640.), px(480.)));
    settle(cx, &fx);
    let window = Bounds {
        origin: Point::default(),
        size: size(px(640.), px(480.)),
    };
    let inside = |b: Bounds<Pixels>| {
        b.left() >= px(0.)
            && b.top() >= px(0.)
            && b.right() <= window.right()
            && b.bottom() <= window.bottom()
    };

    run(cx, &fx, CommandId::OpenKeybindings);
    let card = bounds(cx, &fx, "settings").unwrap();
    assert!(inside(card), "{card:?}");
    assert!(inside(bounds(cx, &fx, "settings-close").unwrap()));
    type_text(cx, &fx, "Go Up");
    assert_eq!(editor_query(cx, &fx), "Go Up", "the search has the keys");
    // Too short for the editor: Settings scrolls to its buttons and rows.
    for id in ["kb-reset-all", "kb-export", "kb-shortcut-navigation.goUp"] {
        let body = bounds(cx, &fx, "settings-body").unwrap();
        let by = body.top() - bounds(cx, &fx, id).unwrap().top();
        cx.update_window(fx.handle, |_, w, cx| {
            let by = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), by));
            w.scroll("settings-body", by, cx)
        })
        .unwrap();
        settle(cx, &fx);
        let b = bounds(cx, &fx, id).unwrap();
        assert!(
            b.top() >= body.top() - px(1.) && b.bottom() <= body.bottom() + px(1.),
            "{id} can be reached: {b:?} in {body:?}"
        );
    }
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    assert_eq!(overlay(cx, &fx), None);

    keys(cx, &fx, "ctrl-,");
    let card = bounds(cx, &fx, "settings").unwrap();
    assert!(inside(card), "{card:?}");
    assert!(inside(bounds(cx, &fx, "settings-close").unwrap()));
    type_text(cx, &fx, "Keyboard Shortcuts");
    // Other rows' descriptions match too, as in the WebView: scroll down.
    cx.update_window(fx.handle, |_, w, cx| {
        w.scroll(
            "settings-body",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-4000.))),
            cx,
        )
    })
    .unwrap();
    settle(cx, &fx);
    click(cx, &fx, "settings-nav-shortcuts");
    assert_eq!(overlay(cx, &fx), Some("keybindings"));
    keys(cx, &fx, "escape");
    assert_eq!(overlay(cx, &fx), None);

    keys(cx, &fx, "ctrl-/");
    assert_eq!(overlay(cx, &fx), Some("cheatsheet"));
    click(cx, &fx, "cheatsheet-edit");
    assert_eq!(overlay(cx, &fx), Some("keybindings"));
}

/// LB:custom-chord-recording (`custom-chord-recording.spec.ts` "configured
/// Ctrl+J M navigates instead of opening Jobs"): a chord on the Jobs
/// Panel's window key is reported when recorded and imported, and once
/// accepted it navigates instead of opening the panel.
#[gpui_kit::test]
fn a_chord_on_a_window_key_says_so_and_then_runs_instead_of_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let pane_path = |cx: &mut TestAppContext| {
        fx.ws.read_with(cx, |ws, cx| {
            ws.active_pane().read(cx).state.path().to_string()
        })
    };
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let alpha = s(&fx.root.join("alpha"));
    pane.update(cx, |p, cx| p.navigate(&alpha, cx));
    settle(cx, &fx);
    run(cx, &fx, CommandId::OpenKeybindings);
    type_text(cx, &fx, "Go Up");
    record(cx, &fx, "navigation.goUp", true);
    keys(cx, &fx, "ctrl-j");
    keys(cx, &fx, "m");
    let warning = texts_in(cx, &fx, "kb-conflict-navigation.goUp");
    assert!(
        warning.iter().any(|t| t.contains("Jobs Panel")),
        "{warning:?}"
    );
    click(cx, &fx, "kb-cancel-navigation.goUp");
    assert_eq!(kb_file(&fx), serde_json::json!({}));

    let file = fx.config.with_file_name("window-chord.json");
    fs::write(&file, r#"{"navigation.goUp": "Ctrl+J M"}"#).unwrap();
    click(cx, &fx, "kb-import");
    cx.simulate_path_prompt_response(move |_| Some(vec![file]));
    settle(cx, &fx);
    assert_eq!(
        texts_in(cx, &fx, "kb-import-status"),
        ["Imported 1 shortcuts; overrides window shortcuts: Jobs Panel"]
    );
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    assert_eq!(overlay(cx, &fx), None);
    keys(cx, &fx, "ctrl-j");
    keys(cx, &fx, "m");
    assert_eq!(pane_path(cx), s(&fx.root), "Go Up ran");
    assert_eq!(overlay(cx, &fx), None, "the Jobs Panel stayed closed");
}

/// Review follow-up: Reset All leaves `settings.json` as the WebView's
/// `reset()` would (every `DEFAULT_SETTINGS` key written, the shell's
/// unmodelled and rejected values included; `sidebarWidth`, `millerWidth`
/// and unknown keys kept).
#[gpui_kit::test]
fn reset_all_leaves_the_file_as_the_webview_reset_does(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        Some(
            r#"{"zoomLevel": 125.5, "backgroundBlur": 2.5, "pluginsEnabled": {"demo": true},
                "defaultFileView": "trace", "showHidden": true, "sidebarWidth": 300,
                "millerWidth": 333, "custom": 1, "settingsVersion": 3}"#,
        ),
    );
    run(cx, &fx, CommandId::OpenSettings);
    click(cx, &fx, "settings-nav-appearance");
    click(cx, &fx, "settings-reset-all");
    click(cx, &fx, "confirm-ok");
    let file = settings_file(&fx);
    assert_eq!(file["zoomLevel"], serde_json::json!(100));
    assert_eq!(file["backgroundBlur"], serde_json::json!(0));
    assert_eq!(file["pluginsEnabled"], serde_json::json!({}));
    assert_eq!(file["defaultFileView"], serde_json::json!(""));
    assert_eq!(file["showHidden"], serde_json::json!(false));
    assert_eq!(file["sidebarWidth"], serde_json::json!(300));
    assert_eq!(file["millerWidth"], serde_json::json!(333));
    assert_eq!(file["custom"], serde_json::json!(1));
    assert_eq!(
        cx.read(|cx| AppState::get(cx).settings.sidebar_width),
        300.0,
        "the shell keeps the sidebar width too"
    );
}

/// Item 8 (RM-25): a zoom, opacity or blur the WebView accepts shows as the
/// WebView shows it, fraction and all, and Zoom steps from where it stands
/// (`zoomIn`: 125.5 → 135.5).
#[gpui_kit::test]
fn fractional_zoom_opacity_and_blur_show_as_stored(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        Some(
            r#"{"zoomLevel": 125.5, "backgroundOpacity": 33.5, "backgroundImage": "/w.png", "backgroundBlur": 2.5}"#,
        ),
    );
    assert_eq!(cx.read(|cx| Tokens::get(cx).scale), 1.255);
    run(cx, &fx, CommandId::OpenSettings);
    click(cx, &fx, "settings-nav-appearance");
    assert_eq!(texts_in(cx, &fx, "setting-value-zoom"), ["125.5"]);
    assert!(texts_in(cx, &fx, "setting-background-opacity")
        .iter()
        .any(|t| t.ends_with("(33.5%)")));
    assert!(texts_in(cx, &fx, "setting-wallpaper-blur")
        .iter()
        .any(|t| t.ends_with("(2.5px)")));
    keys(cx, &fx, "escape");
    run(cx, &fx, CommandId::ZoomIn);
    run(cx, &fx, CommandId::OpenSettings);
    click(cx, &fx, "settings-nav-appearance");
    assert_eq!(texts_in(cx, &fx, "setting-value-zoom"), ["135.5"]);
    assert_eq!(settings_file(&fx)["zoomLevel"], Value::from(135.5));
    assert_eq!(
        settings_file(&fx)["backgroundOpacity"],
        Value::from(33.5),
        "an untouched fraction stays"
    );
}

/// Item 6: a slider step writes `settings.json` off the UI thread, as the
/// WebView's `writeConfigQueued` does: the press changes the setting at
/// once and leaves the file as it was; the write lands when the background
/// work runs.
#[gpui_kit::test]
fn a_slider_step_writes_the_file_off_the_ui_thread(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "preview font");
    let track = bounds(cx, &fx, "setting-slider-preview-font-size").expect("a slider");
    let before = settings_file_or_empty(&fx).get("previewFontSize").cloned();
    let id = ElementId::from(SharedString::from("setting-slider-preview-font-size"));
    cx.update_window(fx.handle, |_, w, cx| {
        w.click_at(
            id.clone(),
            gpui_kit::point(track.size.width - px(1.), track.size.height / 2.),
            cx,
        )
    })
    .unwrap();
    assert_eq!(
        cx.read(|cx| AppState::get(cx).settings.preview_font_size),
        24.0,
        "the setting changes at once"
    );
    assert_eq!(
        settings_file_or_empty(&fx).get("previewFontSize").cloned(),
        before,
        "the UI thread did not write the file"
    );
    settle(cx, &fx);
    assert_eq!(settings_file(&fx)["previewFontSize"].as_f64(), Some(24.));
}

/// Item 6: background slider writes are latest-wins against every other
/// write: steps made in one cycle go out as their last value, and a write
/// made on the UI thread after a step is not overwritten by that step's
/// older background write.
#[gpui_kit::test]
fn background_settings_writes_never_land_over_newer_ones(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| {
        for opacity in [40., 45., 50., 55.] {
            AppState::update_settings_soon(cx, |s| s.background_opacity = opacity);
        }
    });
    settle(cx, &fx);
    assert_eq!(settings_file(&fx)["backgroundOpacity"], Value::from(55));

    // The step's write is started (its cycle ended) but has not run yet.
    cx.update(|cx| AppState::update_settings_soon(cx, |s| s.background_opacity = 30.));
    cx.update(|cx| AppState::update_settings(cx, |s| s.background_opacity = 70.));
    assert_eq!(settings_file(&fx)["backgroundOpacity"], Value::from(70));
    settle(cx, &fx);
    assert_eq!(
        settings_file(&fx)["backgroundOpacity"],
        Value::from(70),
        "the older background write did not land over it"
    );
    assert_eq!(
        cx.read(|cx| AppState::get(cx).settings.background_opacity),
        70.
    );

    // Review A: a step's write started before the WebView's edit was
    // reloaded never merges the older settings over the adopted edit.
    cx.update(|cx| AppState::update_settings_soon(cx, |s| s.background_opacity = 35.));
    let mut on_disk = settings_file(&fx);
    on_disk["theme"] = Value::from("dark");
    fs::write(fx.config.join("settings.json"), on_disk.to_string()).unwrap();
    cx.update(AppState::reload_settings);
    assert_eq!(
        cx.read(|cx| AppState::get(cx).settings.theme.clone()),
        "dark"
    );
    settle(cx, &fx);
    assert_eq!(settings_file(&fx)["theme"], Value::from("dark"));
    assert_eq!(settings_file(&fx)["backgroundOpacity"], Value::from(35));

    // Quitting writes a step still waiting for its background write.
    cx.update(|cx| {
        AppState::update_settings_soon(cx, |s| s.background_opacity = 25.);
        AppState::app_quitting(cx);
    });
    assert_eq!(settings_file(&fx)["backgroundOpacity"], Value::from(25));
}

fn plugin_active(cx: &mut TestAppContext, id: &str) -> bool {
    cx.read(|cx| AppState::get(cx).plugins.registry.owner(id).is_some())
}

/// Item 7: a built-in plugin's switch is stored where the WebView keeps it,
/// `pluginsEnabled` in `settings.json` (`setPluginEnabled`: the id with its
/// state, off included), not in this shell's own state file.
#[gpui_kit::test]
fn plugin_switches_are_stored_in_settings_json(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| explorer_gpui::ui::plugins::set_enabled("ai-columns", false, cx));
    settle(cx, &fx);
    assert_eq!(
        settings_file(&fx)["pluginsEnabled"],
        serde_json::json!({"ai-columns": false})
    );
    cx.update(|cx| explorer_gpui::ui::plugins::set_enabled("ai-columns", true, cx));
    settle(cx, &fx);
    assert_eq!(
        settings_file(&fx)["pluginsEnabled"],
        serde_json::json!({"ai-columns": true})
    );
    assert!(
        state_file(&fx)
            .get("plugins")
            .is_none_or(|p| p.get("ai-columns").is_none()),
        "not in gpui-state.json"
    );
}

/// Item 7: a switch the WebView (or a hand edit) makes reaches this shell:
/// read at start, and applied live when `settings.json` changes.
#[gpui_kit::test]
fn a_plugin_switched_in_settings_json_applies(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        Some(r#"{"pluginsEnabled": {"ai-columns": false, "bad": "yes"}}"#),
    );
    assert!(!plugin_active(cx, "ai-columns"), "read at start");
    fs::write(
        fx.config.join("settings.json"),
        r#"{"pluginsEnabled": {"ai-columns": true}}"#,
    )
    .unwrap();
    fx.config_watch.changed("settings.json");
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(plugin_active(cx, "ai-columns"), "applied live");
}

/// Item 7: a choice this shell stored in `gpui-state.json` before moves to
/// `settings.json` once; a value already in `settings.json` wins.
#[gpui_kit::test]
fn legacy_plugin_switches_move_to_settings_json_once(cx: &mut TestAppContext) {
    let fx = fixture_prepared(
        cx,
        Some(r#"{"pluginsEnabled": {"ai-rename": true}}"#),
        |base| {
            fs::write(
                store_path(&base.join("config")),
                r#"{"plugins": {"ai-columns": false, "ai-rename": false}}"#,
            )
            .unwrap()
        },
    );
    assert!(!plugin_active(cx, "ai-columns"));
    assert_eq!(
        settings_file(&fx)["pluginsEnabled"],
        serde_json::json!({"ai-columns": false, "ai-rename": true})
    );
    assert!(
        state_file(&fx)
            .get("plugins")
            .is_none_or(|p| p.as_object().is_some_and(|m| m.is_empty())),
        "the old copy is dropped"
    );
}

/// Item 10: a description that names a command's shortcut names the
/// user's binding, and nothing once it is unbound (`shortcutSuffix`).
#[gpui_kit::test]
fn row_descriptions_name_the_users_bindings(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let described = |cx: &mut TestAppContext, fx: &Fixture, wanted: &str| {
        texts_in(cx, fx, "setting-show-hidden")
            .iter()
            .any(|t| t == wanted)
    };
    run(cx, &fx, CommandId::OpenSettings);
    click(cx, &fx, "settings-nav-behavior");
    assert!(described(
        cx,
        &fx,
        "Show files and folders starting with a dot (Ctrl+H)"
    ));
    keys(cx, &fx, "escape");
    cx.update(|cx| {
        let mut ov = explorer_gpui::domain::keybindings::Overrides::new();
        ov.insert("view.toggleHidden".into(), Some("Ctrl+Alt+H".into()));
        ov.insert("git.showGraph".into(), None);
        AppState::set_keybindings(cx, ov);
    });
    run(cx, &fx, CommandId::OpenSettings);
    click(cx, &fx, "settings-nav-behavior");
    assert!(described(
        cx,
        &fx,
        "Show files and folders starting with a dot (Ctrl+Alt+H)"
    ));
    click(cx, &fx, "settings-nav-experimental");
    assert!(texts_in(cx, &fx, "setting-enable-git-graph").iter().any(|t| t
        == "Show the repo's commit graph in the active pane (command palette: Git: Toggle Commit Graph)"));
}

/// The config folder's watch registers on the blocking pool, never the UI
/// thread (PV-a2-W1): while it hangs (a config folder on a hung mount) the
/// window opens and lists, and once it lands an outside edit applies.
#[gpui_kit::test]
fn a_hung_config_watch_registration_leaves_the_window_working(cx: &mut TestAppContext) {
    let config_watch = ManualConfigWatcher::default();
    config_watch.stall();
    let fx = fixture_config_watch(cx, None, |_| {}, false, config_watch);
    assert!(
        names(cx, &fx).contains(&"notes.txt".to_string()),
        "the window lists while the config watch registers"
    );
    assert!(fx.config_watch.watched().is_empty(), "not registered yet");
    fx.config_watch.release();
    settle(cx, &fx);
    assert_eq!(fx.config_watch.watched(), std::slice::from_ref(&fx.config));
    fs::write(fx.config.join("settings.json"), r#"{"showHidden": true}"#).unwrap();
    assert_eq!(fx.config_watch.changed("settings.json"), 1);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(names(cx, &fx).contains(&".hidden".to_string()));
}

/// Watch-before-list (DV2 review): the settings are read at launch, before
/// the config watch registers; an edit made while it registers is adopted
/// once it lands, though the watch never heard it.
#[gpui_kit::test]
fn a_settings_edit_made_while_the_config_watch_registers_is_adopted(cx: &mut TestAppContext) {
    let config_watch = ManualConfigWatcher::default();
    config_watch.stall();
    let fx = fixture_config_watch(cx, None, |_| {}, false, config_watch);
    assert!(!names(cx, &fx).contains(&".hidden".to_string()));
    fs::write(fx.config.join("settings.json"), r#"{"showHidden": true}"#).unwrap();
    fx.config_watch.release();
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(
        names(cx, &fx).contains(&".hidden".to_string()),
        "the edit made before the watch landed applies"
    );
}

/// RM-2 layout: the Terminal section's line-editing list
/// (`.terminal-shortcut-list`): every row spans the list, the 160px
/// recorders line up in one column (a row's reset sits after its
/// recorder), and nothing overlaps or leaves its row, at 100% and 150%.
#[gpui_kit::test]
fn the_line_editing_list_rows_span_it_and_their_recorders_line_up(cx: &mut TestAppContext) {
    use common::layout::{self, Axis, Rect, Role};
    let fx = fixture_with(
        cx,
        Some(r#"{"terminalShortcuts": {"deleteWordBackward": "Ctrl+Y", "clearScreen": ""}}"#),
    );
    for zoom in [100u32, 150] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        settle(cx, &fx);
        run(cx, &fx, CommandId::OpenSettings);
        type_text(cx, &fx, "line editing");
        let list = bounds(cx, &fx, "terminal-shortcut-list").expect("the list");
        let ids = [
            "beginningOfLine",
            "endOfLine",
            "wordLeft",
            "wordRight",
            "deleteWordBackward",
            "killLineBackward",
            "killLineForward",
            "clearScreen",
        ];
        let mut recorder_right = None;
        for id in ids {
            let row = bounds(cx, &fx, &format!("terminal-shortcut-row-{id}")).expect(id);
            assert!(
                (row.left() - list.left()).abs() < px(0.5)
                    && (row.right() - list.right()).abs() < px(0.5),
                "{zoom}%: {id} spans the list: {row:?} in {list:?}"
            );
            let rec = bounds(cx, &fx, &format!("terminal-shortcut-{id}")).expect(id);
            assert!(
                (rec.size.width - px(160. * zoom as f32 / 100.)).abs() < px(1.),
                "{zoom}%: {id} recorder is 160px: {rec:?}"
            );
            let reset = bounds(cx, &fx, &format!("terminal-shortcut-reset-{id}"));
            assert_eq!(
                reset.is_some(),
                matches!(id, "deleteWordBackward" | "clearScreen"),
                "{zoom}%: {id}: a reset only for a user entry"
            );
            if reset.is_none() {
                let right = rec.right();
                let first = *recorder_right.get_or_insert(right);
                assert!(
                    (right - first).abs() < px(0.5),
                    "{zoom}%: {id} recorder column"
                );
                assert!(
                    (right - row.right()).abs() < px(0.5),
                    "{zoom}%: {id} ends the row"
                );
            }
        }
        let surface = cx
            .update_window(fx.handle, |_, w, _| {
                layout::collect(
                    w,
                    "terminal-shortcut-list",
                    &["terminal-shortcut-list"],
                    Rect::of(list),
                    Axis::Y,
                    |id| {
                        if id.starts_with("terminal-shortcut-row-") {
                            Some(Role::Item)
                        } else if id.starts_with("terminal-shortcut-") {
                            Some(Role::Part)
                        } else {
                            None
                        }
                    },
                )
            })
            .unwrap();
        assert!(surface.nodes.len() >= 18, "{}", surface.nodes.len());
        layout::assert_clean(&surface, &format!("line-editing list at {zoom}%"));
        keys(cx, &fx, "escape escape");
        assert_eq!(overlay(cx, &fx), None);
    }
}

/// The widths of the texts painted inside `id` (window px).
fn text_widths_in(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Vec<(String, Pixels)> {
    let want = ElementId::from(SharedString::from(id.to_string()));
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| (t.text().to_string(), t.bounds().size.width))
            .collect()
    })
    .unwrap()
}

/// KIT-B-R9 (`SettingRow.svelte:38-56`): a row is a flex line, label and
/// description on the left (`.setting-info`, `min-width: 0`, no width of
/// its own), the control at its own width at the right end
/// (`justify-content: space-between`, no gap): a switch 44px
/// (`.toggle { flex: 0 0 44px }`), a range 140px (`.range-input`), a text
/// field 160px (`.text-input`), a `<select>` as wide as its widest option
/// plus its 12px/28px padding. So the description runs right up to the
/// control and wraps there, not at a fixed control column; the rows hold
/// the layout invariants at each window width and zoom.
#[gpui_kit::test]
fn settings_descriptions_run_to_their_controls_at_every_width_and_zoom(cx: &mut TestAppContext) {
    use common::layout::{self, Axis, Rect, Role};
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    // (row, the control's own width in design px, if fixed by its CSS).
    let rows: [(&str, Option<f32>); 8] = [
        ("theme", None),
        ("thumbnail-size", None),
        ("show-sidebar", Some(44.)),
        ("warm-window", Some(44.)),
        ("default-pane-layout", None),
        ("recent-items", None),
        ("preview-font-size", Some(140.)),
        ("ffmpeg-path", Some(160.)),
    ];
    click(cx, &fx, "settings-nav-appearance");
    let appearance_rows = [
        ("app-icon", Some(144.)),
        ("show-sidebar", Some(44.)),
        ("thumbnail-size", None),
        ("background-opacity", Some(140.)),
        ("background-image", Some(200.)),
    ];
    let _ = rows;
    for zoom in [100u32, 140] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        let z = zoom as f32 / 100.;
        for width in [700f32, 1200., 1920.] {
            VisualTestContext::from_window(fx.handle, cx)
                .simulate_resize(size(px(width), px(900.)));
            settle(cx, &fx);
            let context = format!("{width}px at {zoom}%");
            for (id, own) in appearance_rows {
                let row = bounds(cx, &fx, &format!("setting-{id}")).expect(id);
                let info = bounds(cx, &fx, &format!("setting-{id}-info")).expect(id);
                let control = bounds(cx, &fx, &format!("setting-control-{id}")).expect(id);
                assert!(
                    (row.right() - control.right() - px(16. * z)).abs() < px(1.5),
                    "{context}: {id}'s control sits 16px inside row: {control:?} in {row:?}"
                );
                assert!(
                    (info.left() - row.left() - px(16. * z)).abs() < px(1.5)
                        && (control.left() - info.right() - px(20. * z)).abs() < px(1.5),
                    "{context}: {id}'s description keeps 20px gap before control: {info:?}, {control:?}"
                );
                if let Some(own) = own {
                    assert!(
                        (control.size.width - px(own * z)).abs() < px(1.5),
                        "{context}: {id}'s control is its own {own}px: {control:?}"
                    );
                }
            }
            let surface = cx
                .update_window(fx.handle, |_, w, _| {
                    let body = w.find("settings-body").bounds();
                    layout::collect(
                        w,
                        "settings-body",
                        &["settings-body"],
                        Rect::of(body),
                        Axis::Y,
                        |el| {
                            let row = |suffix: &str| {
                                appearance_rows
                                    .iter()
                                    .any(|(id, _)| el == format!("setting-{id}{suffix}"))
                            };
                            if row("") {
                                Some(Role::Item)
                            } else if row("-info")
                                || appearance_rows
                                    .iter()
                                    .any(|(id, _)| el == format!("setting-control-{id}"))
                            {
                                Some(Role::Part)
                            } else {
                                None
                            }
                        },
                    )
                })
                .unwrap();
            layout::assert_clean(&surface, &context);
        }
    }
    // A `<select>` is as wide as its widest option, whichever is chosen:
    // Thumbnail Size shows "Medium" and fits "Extra Large".
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 100.));
    settle(cx, &fx);
    filter_settings(cx, &fx, "thumbnail size");
    let trigger = bounds(cx, &fx, "setting-select-thumbnail-size").expect("the select");
    click(cx, &fx, "setting-select-thumbnail-size");
    let widest = text_widths_in(cx, &fx, "setting-options-thumbnail-size")
        .into_iter()
        .map(|(_, w)| w)
        .fold(px(0.), |a, b| a.max(b));
    assert!(widest > px(0.), "the options are listed");
    assert!(
        trigger.size.width + px(1.) >= widest + px(12. + 28. + 2.),
        "the select fits its widest option ({widest:?}): {trigger:?}"
    );
    keys(cx, &fx, "escape");
}

/// KIT-B-R9 / RM-27: the WebView's Settings card has no footer: its
/// `.dialog-content` scrolls to the card's bottom edge
/// (`SettingsDialog.svelte`: `.dialog-content { flex: 1; overflow-y: auto }`),
/// and it has no Reset All Settings control (its store's `reset()` has no
/// caller). The shell's Reset All Settings stays, at the end of the
/// scrolled rows rather than in a pinned footer, and like the rows it is
/// not shown while the filter matches only some settings.
#[gpui_kit::test]
fn reset_all_settings_scrolls_with_the_rows_and_no_footer_is_pinned(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    click(cx, &fx, "settings-nav-appearance");
    let card = bounds(cx, &fx, "settings").expect("the card");
    let body = bounds(cx, &fx, "settings-body").expect("the rows");
    assert!(
        card.bottom() - body.bottom() < px(2.),
        "the rows run to the card's bottom edge: {body:?} in {card:?}"
    );
    let reset = bounds(cx, &fx, "settings-reset-all").expect("the reset");
    let zoom_row = bounds(cx, &fx, "setting-zoom").expect("the last row");
    assert!(
        reset.top() >= zoom_row.bottom(),
        "after the last card: {reset:?} under {zoom_row:?}"
    );
    // Scrolled to, it confirms as before.
    click(cx, &fx, "settings-reset-all");
    assert!(exists(cx, &fx, "confirm-ok"), "asks first");
    click(cx, &fx, "confirm-cancel");
    filter_settings(cx, &fx, "theme");
    assert!(
        !exists(cx, &fx, "settings-reset-all"),
        "a filtered list shows only what matches"
    );
}

// ── Dialog chrome (batch DLGPOS) ──────────────────────────────────────────

fn resize(cx: &mut TestAppContext, fx: &Fixture, w: f32, h: f32) {
    VisualTestContext::from_window(fx.handle, cx).simulate_resize(size(px(w), px(h)));
    settle(cx, fx);
}

fn zoom(cx: &mut TestAppContext, fx: &Fixture, zoom: f32) {
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
    settle(cx, fx);
}

/// The top paint at `p` (window px), as a solid colour.
fn top_colour(cx: &mut TestAppContext, fx: &Fixture, p: (f32, f32)) -> Option<gpui_kit::Hsla> {
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    match common::paint::top_paint(&quads, scale, gpui_kit::point(p.0, p.1)) {
        Some(common::paint::Paint::Solid(c)) => Some(c),
        _ => None,
    }
}

/// #2271: Settings puts its search field and section list in a 212px sidebar
/// on the left (switching to a strip above the settings when narrow <= 640px),
/// and the close button in the header's right corner.
#[gpui_kit::test]
fn the_settings_filter_sits_in_the_sidebar_and_close_in_the_corner(cx: &mut TestAppContext) {
    use common::layout::{self, Axis, Rect, Role};
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    for z in [100f32, 140.] {
        zoom(cx, &fx, z);
        let scale = z / 100.;
        for (w, h) in [(1600f32, 1000f32), (1000., 800.)] {
            resize(cx, &fx, w, h);
            let context = format!("{w}x{h} at {z}%");
            let sidebar = Rect::of(bounds(cx, &fx, "settings-sidebar").unwrap());
            let main = Rect::of(bounds(cx, &fx, "settings-main").unwrap());
            let filter = Rect::of(bounds(cx, &fx, "settings-filter").unwrap());
            let close = Rect::of(bounds(cx, &fx, "settings-close").unwrap());
            let card_w = (w * 0.90 / scale).min(900.0);
            if card_w <= 640.0 {
                assert!(
                    sidebar.y1 <= main.y0 + 1.0,
                    "{context}: narrow puts sidebar above main: {sidebar:?} / {main:?}"
                );
            } else {
                assert!(
                    (sidebar.width() - 212. * scale).abs() <= 1.5,
                    "{context}: sidebar is 212px: {sidebar:?}"
                );
                assert!(
                    sidebar.x1 <= main.x0 + 1.0,
                    "{context}: sidebar sits left of main: {sidebar:?} / {main:?}"
                );
            }
            assert!(
                filter.x0 >= sidebar.x0 && filter.x1 <= sidebar.x1 + 1.0,
                "{context}: filter lives in sidebar: {filter:?} in {sidebar:?}"
            );
            let header = Rect::of(bounds(cx, &fx, "settings-header").unwrap());
            assert!(
                (header.x1 - close.x1 - if card_w <= 640. { 10. } else { 14. } * scale).abs()
                    <= 1.5,
                "{context}: close in the right corner: {close:?} in {header:?}"
            );
            let surface = cx
                .update_window(fx.handle, |_, win, _| {
                    layout::collect(
                        win,
                        "settings header",
                        &["settings-header"],
                        header,
                        Axis::Y,
                        |id| (id == "settings-close").then_some(Role::Item),
                    )
                })
                .unwrap();
            layout::assert_clean(&surface, &context);
        }
    }
    let t = cx.read(|cx| Tokens::get(cx).t);
    let header = Rect::of(bounds(cx, &fx, "settings-header").unwrap());
    let same = |c: Option<gpui_kit::Hsla>, want| {
        c.is_some_and(|c| common::paint::same(c, explorer_gpui::ui::theme::hsla(want)))
    };
    assert!(
        same(
            top_colour(cx, &fx, (header.x0 + 4., (header.y0 + header.y1) / 2.)),
            t.background
        ),
        "the card it sits on is --background-solid"
    );
}

/// TEXT-O4: `UserReportDialog.svelte:522` sets only its `<h2>`'s size (18px),
/// so the UA's `h2 { font-weight: bold }` holds. Run 2026-12-12-212333 at
/// 140%: "Report Issue" 154px in the WebView, 149 in the shell's semibold.
#[gpui_kit::test]
fn dialog_titles_take_their_headings_weight(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    zoom(cx, &fx, 140.);
    run(cx, &fx, CommandId::ReportIssue);
    let header = ElementId::from("report-header");
    let (size, weight) = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|t| t.path().contains(&header) && t.text() == "Report Issue")
                .map(|t| (t.font_size(), t.font_weight()))
        })
        .unwrap()
        .expect("the title is painted in the header");
    assert_eq!(weight, gpui_kit::FontWeight::BOLD);
    assert!((f32::from(size) - 18. * 1.4).abs() <= 0.01, "{size:?}");
}

/// `PX2-N15`: Keyboard Shortcuts lists the commands that have
/// a default chord (`getAllCommands().filter(cmd => cmd.shortcut)`), keys
/// as the WebView shows them ("←", not "Left"); its search field is 8px
/// 12px padding round a 13px `normal` line (33.7px, the shell's was
/// 27.7); each row is 6px padding round the Chord `.header-btn` (8+8
/// padding, a 12px `normal` line: 32.5px), 4px apart (48.5px pitch, the
/// WebView's ~67px at 140%). In Settings the list fills the height left
/// (#2323).
#[gpui_kit::test]
fn the_shortcut_editor_fills_settings_with_webview_rows(cx: &mut TestAppContext) {
    use common::layout::{self, Axis, Rect, Role};
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenKeybindings);
    // The editor's model leaves them out (`editor_groups`, what the list
    // draws), and the list does not show them filtered either (it builds
    // only the rows in view, so an unfiltered absence would prove nothing).
    let listed: Vec<CommandId> =
        explorer_gpui::domain::keybindings::editor_groups(&Default::default(), "")
            .into_iter()
            .flat_map(|(_, ids)| ids)
            .collect();
    for id in [CommandId::OpenRecycleBin, CommandId::GoHome] {
        assert!(!listed.contains(&id), "{id:?} has no default chord");
    }
    for (query, row) in [
        ("recycle bin", "kb-row-navigation.openRecycleBin"),
        ("go to home", "kb-row-navigation.goHome"),
    ] {
        type_text(cx, &fx, query);
        assert!(!exists(cx, &fx, row), "{row} is listed");
        keys(cx, &fx, "escape");
    }
    type_text(cx, &fx, "go back");
    assert_eq!(
        shown_shortcut(cx, &fx, "navigation.goBack"),
        [default_shortcut(CommandId::GoBack)]
    );
    keys(cx, &fx, "escape");
    for z in [100f32, 140.] {
        zoom(cx, &fx, z);
        let scale = z / 100.;
        for (w, h) in [(1600f32, 1000f32), (1600., 900.), (1000., 560.)] {
            resize(cx, &fx, w, h);
            let context = format!("{w}x{h} at {z}%");
            let main = Rect::of(bounds(cx, &fx, "settings-main").unwrap());
            let search = Rect::of(bounds(cx, &fx, "kb-search").unwrap());
            let list = Rect::of(bounds(cx, &fx, "kb-list").unwrap());
            let line = |size: f32| size * 1.2109375;
            assert!(
                (search.height() - (18. + line(13.)) * scale).abs() <= 2.,
                "{context}: the search field is {} tall",
                search.height()
            );
            // The list takes the height left in Settings and scrolls itself.
            assert!(
                (main.y1 - (list.y1 + 24. * scale)).abs() <= 2.,
                "{context}: the list ends 24px above the card's edge: {list:?} in {main:?}"
            );
            // The first group's first two rows (in view: the list opens at
            // its top).
            let groups = explorer_gpui::domain::keybindings::editor_groups(&Default::default(), "");
            let key = |i: usize| {
                format!(
                    "kb-row-{}",
                    explorer_gpui::domain::commands::spec(groups[0].1[i]).key
                )
            };
            let a = Rect::of(bounds(cx, &fx, &key(0)).unwrap());
            let b = Rect::of(bounds(cx, &fx, &key(1)).unwrap());
            let row = (12. + 16. + 2. + line(12.)) * scale;
            // Each padding, line and edge rounds to whole pixels
            // (`Tokens::px`; GPUI's 1px border does not zoom).
            let slack = if z == 100. { 1.5 } else { 3. };
            assert!(
                (a.height() - row).abs() <= slack,
                "{context}: a row is {} tall, CSS {row}",
                a.height()
            );
            let pitch = b.y0 - a.y0;
            assert!(
                (pitch - (row + 4. * scale)).abs() <= slack,
                "{context}: the row pitch is {pitch}, CSS {}",
                row + 4. * scale
            );
            let surface = cx
                .update_window(fx.handle, |_, win, _| {
                    layout::collect(win, "shortcut list", &["kb-list"], list, Axis::Y, |id| {
                        id.starts_with("kb-row-").then_some(Role::Item)
                    })
                })
                .unwrap();
            layout::assert_clean(&surface, &context);
        }
    }
}

/// `PX2-N15` row pitch: a shortcut row is 6px padding round the Chord
/// `.header-btn` (8+8 padding, a 12px CSS `normal` line, 1px edges), the
/// rows 4px apart (`KeybindingsSettings.svelte:427-453`). WebKit lays the
/// `normal` line at whole device pixels (15px at 100%, 20px at 140%) and
/// floors the 1px edges to one device pixel, so the pitch is 49px at 100%
/// and 66.8px at 140% (the parity run's Chord tops 365, 432, 499, 565, 632,
/// 699, 766, 832: 66.7 a row). GPUI rounded each length and stepped 66, so
/// the eighth row sat 5px high. Rows sit at that fractional pitch with no
/// drift over a group.
#[gpui_kit::test]
fn the_shortcut_rows_step_webkits_pitch_without_drift(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenKeybindings);
    let groups = explorer_gpui::domain::keybindings::editor_groups(&Default::default(), "");
    let (_, first) = &groups[0];
    assert!(
        first.len() >= 8,
        "the first group has eight rows: {first:?}"
    );
    let key = |i: usize| {
        format!(
            "kb-row-{}",
            explorer_gpui::domain::commands::spec(first[i]).key
        )
    };
    for z in [100f32, 140.] {
        zoom(cx, &fx, z);
        resize(cx, &fx, 1600., 1000.);
        let pitch = if z == 100. { 49. } else { 66.8 };
        let top = |cx: &mut TestAppContext, i: usize| {
            common::layout::Rect::of(bounds(cx, &fx, &key(i)).unwrap()).y0
        };
        let y0 = top(cx, 0);
        for i in 1..8 {
            let at = top(cx, i) - y0;
            assert!(
                (at - pitch * i as f32).abs() <= 1.,
                "{z}%: row {i} starts {at} below row 0, CSS {}",
                pitch * i as f32
            );
        }
    }
}

/// Batch FRAC review: the frame right after the window grows builds the
/// shortcut rows to the list's new bottom (the list's view was the
/// previous layout's, so a short window that grew left it blank below).
#[gpui_kit::test]
fn the_first_frame_after_the_window_grows_fills_the_shortcut_list(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenKeybindings);
    resize(cx, &fx, 1600., 300.);
    let keys: Vec<String> =
        explorer_gpui::domain::keybindings::editor_groups(&Default::default(), "")
            .iter()
            .flat_map(|(_, ids)| {
                ids.iter()
                    .map(|id| format!("kb-row-{}", explorer_gpui::domain::commands::spec(*id).key))
            })
            .collect();
    VisualTestContext::from_window(fx.handle, cx).simulate_resize(size(px(1600.), px(1000.)));
    // The frame the resize drew, nothing settled or redrawn.
    let (view, bottom) = cx
        .update_window(fx.handle, |_, w, _| {
            let view = common::layout::Rect::of(w.find("kb-list").bounds());
            let bottom = keys
                .iter()
                .filter_map(|k| {
                    w.try_find(k.clone())
                        .map(|e| f32::from(e.bounds().bottom()))
                })
                .fold(0., f32::max);
            (view, bottom)
        })
        .unwrap();
    assert!(
        view.y1 - view.y0 >= 399.,
        "the list grew to 400px: {view:?}"
    );
    // The last row built reaches the bottom, less a group's 16px gap.
    assert!(
        bottom >= view.y1 - 17.,
        "rows reach the list's bottom y{}: they end at y{bottom}",
        view.y1
    );
}

/// `PX2-N15` windowing: the shortcut list builds only the rows its
/// view shows and the overscan, opened and wheeled to the end, and the
/// rows it builds cover the view.
#[gpui_kit::test]
fn the_shortcut_list_builds_only_the_rows_in_view(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenKeybindings);
    let keys: Vec<String> =
        explorer_gpui::domain::keybindings::editor_groups(&Default::default(), "")
            .iter()
            .flat_map(|(_, ids)| {
                ids.iter()
                    .map(|id| format!("kb-row-{}", explorer_gpui::domain::commands::spec(*id).key))
            })
            .collect();
    let n = keys.len();
    for z in [100f32, 140.] {
        zoom(cx, &fx, z);
        resize(cx, &fx, 1600., 1000.);
        let check = |cx: &mut TestAppContext, what: &str| {
            let (view, built) = cx
                .update_window(fx.handle, |_, w, cx| {
                    w.render_frame(cx);
                    let view = common::layout::Rect::of(w.find("kb-list").bounds());
                    let built: Vec<common::layout::Rect> = keys
                        .iter()
                        .filter_map(|k| {
                            w.try_find(k.clone())
                                .map(|e| common::layout::Rect::of(e.bounds()))
                        })
                        .collect();
                    (view, built)
                })
                .unwrap();
            // At most the card's 710px over 49px rows, plus 3 a side.
            let bound = 710 / 45 + 2 + 2 * 3;
            assert!(
                !built.is_empty() && built.len() <= bound,
                "{z}%, {what}: {} rows built of {n}",
                built.len()
            );
            for y in [(view.y0 + view.y1) / 2., view.y1 - 1.] {
                assert!(
                    // A row, or the 16px group gap and 29.5px title round it.
                    built
                        .iter()
                        .any(|r| r.y0 - 30. * z <= y && r.y1 + 20. * z > y),
                    "{z}%, {what}: a row (or its group's gap) covers y{y}: {built:?}"
                );
            }
        };
        assert!(n > 20, "the editor lists {n} shortcuts");
        check(cx, "opened");
        let centre = bounds(cx, &fx, "kb-list").unwrap().center();
        gpui_kit::VisualTestContext::from_window(fx.handle, cx).simulate_event(
            gpui_kit::ScrollEvent {
                position: centre,
                delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-1e6))),
                ..Default::default()
            },
        );
        settle(cx, &fx);
        check(cx, "wheeled to the end");
        gpui_kit::VisualTestContext::from_window(fx.handle, cx).simulate_event(
            gpui_kit::ScrollEvent {
                position: centre,
                delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(1e6))),
                ..Default::default()
            },
        );
        settle(cx, &fx);
    }
}

/// FP-K1 (`resolveWindowKey`): Ctrl+F stays the filter's after Filter
/// Current Directory is rebound and does nothing while the filter is open
/// (the keyboard stays where it is), and Ctrl+J, Ctrl+, and Ctrl+\ win over
/// a user binding on the same keys unless it is a chord starting with them.
#[gpui_kit::test]
fn ctrl_f_and_the_window_keys_win_over_a_plain_user_binding(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let bind = |cx: &mut TestAppContext, pairs: &[(&str, &str)]| {
        cx.update(|cx| {
            let mut ov = AppState::get(cx).store.keybindings.clone();
            for (k, v) in pairs {
                ov.insert(k.to_string(), Some(v.to_string()));
            }
            AppState::set_keybindings(cx, ov);
        });
        settle(cx, &fx);
    };
    let filter = |cx: &mut TestAppContext| {
        fx.ws.read_with(cx, |ws, cx| {
            let st = &ws.active_pane().read(cx).state;
            st.filter_open.then(|| st.filter().to_string())
        })
    };
    bind(
        cx,
        &[
            ("general.filterCurrentDir", "Ctrl+Shift+L"),
            ("view.toggleSidebar", "Ctrl+J"),
            ("view.toggleHidden", "Ctrl+,"),
        ],
    );
    keys(cx, &fx, "ctrl-f");
    assert_eq!(filter(cx), Some(String::new()), "Ctrl+F still opens it");
    type_text(cx, &fx, "ta");
    keys(cx, &fx, "enter");
    keys(cx, &fx, "ctrl-f");
    type_text(cx, &fx, "x");
    assert_eq!(
        filter(cx),
        Some("ta".to_string()),
        "Ctrl+F with the filter open left the keyboard on the list"
    );
    keys(cx, &fx, "escape");
    assert_eq!(filter(cx), None);
    keys(cx, &fx, "ctrl-shift-l");
    assert_eq!(filter(cx), Some(String::new()), "the new binding works too");
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");

    let sidebar = sidebar_shown(cx);
    let hidden = cx.read(|cx| AppState::get(cx).settings.show_hidden);
    keys(cx, &fx, "ctrl-j");
    assert_eq!(overlay(cx, &fx), Some("jobs"), "Ctrl+J opens Jobs");
    assert_eq!(sidebar_shown(cx), sidebar, "the user binding did not run");
    keys(cx, &fx, "escape");
    keys(cx, &fx, "ctrl-,");
    assert_eq!(overlay(cx, &fx), Some("settings"), "Ctrl+, opens Settings");
    assert_eq!(
        cx.read(|cx| AppState::get(cx).settings.show_hidden),
        hidden,
        "the user binding did not run"
    );
    keys(cx, &fx, "escape");
    assert_eq!(overlay(cx, &fx), None);

    // A chord starting with Ctrl+J takes it.
    bind(cx, &[("view.toggleSidebar", "Ctrl+J Ctrl+B")]);
    keys(cx, &fx, "ctrl-j ctrl-b");
    assert_eq!(overlay(cx, &fx), None, "the chord kept Ctrl+J");
    assert_eq!(sidebar_shown(cx), !sidebar, "the chord ran");
}

// ── Fix-history rules (batch SCAR2) ────────────────────────────────────────

/// A:035, A:017: the sidebar and the Source Control panel have separate
/// keys, each leaving the other alone, and every toggle reads the current
/// state (a second press undoes the first), the palette's Toggle Files
/// Sidebar included.
#[gpui_kit::test]
fn sidebar_and_scm_toggles_are_separate_and_follow_the_current_state(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    assert!(sidebar_shown(cx));
    assert!(!exists(cx, &fx, "scm-panel"));
    keys(cx, &fx, "ctrl-shift-g");
    assert!(exists(cx, &fx, "scm-panel"), "Ctrl+Shift+G shows the panel");
    assert!(sidebar_shown(cx), "and leaves the sidebar");
    keys(cx, &fx, "ctrl-b");
    assert!(!sidebar_shown(cx), "Ctrl+B hides the sidebar");
    assert!(exists(cx, &fx, "scm-panel"), "and leaves the panel");
    keys(cx, &fx, "ctrl-b");
    assert!(sidebar_shown(cx), "a second Ctrl+B shows it again");
    keys(cx, &fx, "ctrl-shift-g");
    assert!(
        !exists(cx, &fx, "scm-panel"),
        "a second Ctrl+Shift+G hides it"
    );
    assert!(sidebar_shown(cx));
    run(cx, &fx, CommandId::FocusFilesSidebar);
    assert!(
        !sidebar_shown(cx),
        "Toggle Files Sidebar hides a shown sidebar"
    );
    run(cx, &fx, CommandId::FocusFilesSidebar);
    assert!(sidebar_shown(cx), "and shows a hidden one");
}

/// `57d91c031`, `fdf7d29b2`, `1ac6b0172`: Super+Alt+L / ' / P / ; split
/// the pane left, right, up and down (Super is GPUI's platform modifier
/// on Linux and Windows, Cmd on macOS, so the defaults fire without the
/// WebKitGTK workaround); the cheatsheet names the modifier as the
/// WebView does (Super off macOS, never "Cmd" on Linux). Ctrl+M is New
/// Pane at once, never a chord prefix, and the chords keep Alt+M.
#[gpui_kit::test]
fn the_super_alt_split_keys_and_alt_m_chords_work_and_read_as_the_webview(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let active_rect = |cx: &mut TestAppContext| {
        fx.ws.read_with(cx, |ws, _| {
            let tab = ws.workspace().active_tab();
            let rects = tab.root.rects();
            let r = rects.iter().find(|r| r.0 == tab.active).copied().unwrap();
            (rects.len(), r.1 + r.3 / 2., r.2 + r.4 / 2.)
        })
    };
    for (keystroke, dx, dy) in [
        ("super-alt-l", -1., 0.),
        ("super-alt-'", 1., 0.),
        ("super-alt-p", 0., -1.),
        ("super-alt-;", 0., 1.),
    ] {
        let (count, x, y) = active_rect(cx);
        keys(cx, &fx, keystroke);
        let (after, nx, ny) = active_rect(cx);
        assert_eq!(after, count + 1, "{keystroke} split the pane");
        assert!(
            (nx - x) * dx >= 0. && (ny - y) * dy >= 0. && (nx - x, ny - y) != (0., 0.),
            "{keystroke}: the new pane went the wrong way ({x},{y}) -> ({nx},{ny})"
        );
    }
    let (count, ..) = active_rect(cx);
    keys(cx, &fx, "ctrl-m");
    assert_eq!(active_rect(cx).0, count + 1, "Ctrl+M adds a pane at once");

    let bars = |cx: &mut TestAppContext| {
        cx.update_window(fx.handle, |_, w, _| w.find_all("nav-bar").len())
            .unwrap()
    };
    let shown = bars(cx);
    keys(cx, &fx, "alt-m d");
    assert_eq!(bars(cx), shown - 1, "Alt+M D hides the pane's address bar");
    keys(cx, &fx, "alt-m d");
    assert_eq!(bars(cx), shown);

    keys(cx, &fx, "ctrl-/");
    let texts = texts_in(cx, &fx, "cheatsheet");
    let meta = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Super"
    };
    assert!(
        texts.contains(&format!("{meta}+Alt+L")),
        "Split Pane Left reads {meta}+Alt+L: {texts:?}"
    );
    if !cfg!(target_os = "macos") {
        assert!(!texts.iter().any(|t| t.contains("Cmd")), "{texts:?}");
    }
}

/// `08e3d437d`: while a shortcut is recording, every key goes to the
/// recorder: a key bound to a window command (Ctrl+B, Ctrl+Shift+G) is
/// recorded and never runs, and Escape cancels the recording only.
#[gpui_kit::test]
fn a_recording_swallows_window_keys(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenKeybindings);
    type_text(cx, &fx, "copy");
    assert!(sidebar_shown(cx));
    for (stroke, shown) in [("ctrl-b", "Ctrl+B"), ("ctrl-shift-g", "Ctrl+Shift+G")] {
        record(cx, &fx, "edit.copy", false);
        keys(cx, &fx, stroke);
        assert!(sidebar_shown(cx), "{stroke} did not toggle the sidebar");
        assert!(!exists(cx, &fx, "scm-panel"), "{stroke} opened no panel");
        assert!(
            texts_in(cx, &fx, "kb-conflict-edit.copy")
                .concat()
                .contains("Conflicts with"),
            "{stroke} was recorded ({shown})"
        );
        keys(cx, &fx, "escape");
    }
    assert_eq!(overlay(cx, &fx), Some("keybindings"));
    assert_eq!(editor_query(cx, &fx), "copy");
}

// KEYS-R1 (#2176): the overrides live in `keybindings.json`, which the
// WebView reads and writes too (`tests/state/keybindings-file.test.ts`).

fn kb_path(fx: &Fixture) -> PathBuf {
    fx.config.join("keybindings.json")
}

/// The whole file, stamp included.
fn kb_document(fx: &Fixture) -> Value {
    serde_json::from_slice(&fs::read(kb_path(fx)).unwrap()).unwrap()
}

/// The config watcher reports `keybindings.json` (another shell, an editor).
fn kb_changed(cx: &mut TestAppContext, fx: &Fixture) {
    assert_eq!(fx.config_watch.changed("keybindings.json"), 1);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, fx);
}

/// The chord `id` runs on now, GPUI spelling.
fn bound(cx: &mut TestAppContext, id: CommandId) -> Option<String> {
    cx.read(|cx| explorer_gpui::ui::actions::shortcut(cx, id))
}

fn set_override(cx: &mut TestAppContext, fx: &Fixture, id: &str, keys: Option<&str>) {
    cx.update(|cx| {
        let mut next = AppState::get(cx).store.keybindings.clone();
        next.insert(id.into(), keys.map(str::to_string));
        AppState::set_keybindings(cx, next);
    });
    settle(cx, fx);
}

/// A profile the shell used before `keybindings.json` moves its overrides
/// and stamp there once (`planKeybindingsLoad`'s legacy seed), and
/// `gpui-state.json` drops them, so deleting the file later stays a reset.
/// The stamp file is kept.
#[gpui_kit::test]
fn the_shells_old_overrides_move_to_keybindings_json_once(cx: &mut TestAppContext) {
    let fx = fixture_prepared(cx, None, |base| {
        let config = base.join("config");
        fs::write(
            store_path(&config),
            r#"{"bookmarks":["/b"],"keybindings":{"edit.copy":"Ctrl+Shift+Y","edit.paste":null}}"#,
        )
        .unwrap();
        fs::write(config.join("gpui-keybindings-version.json"), "1").unwrap();
    });
    assert_eq!(
        kb_document(&fx),
        serde_json::json!({"$version": 1, "edit.copy": "Ctrl+Shift+Y", "edit.paste": null})
    );
    assert_eq!(bound(cx, CommandId::Copy).as_deref(), Some("ctrl-shift-y"));
    assert_eq!(bound(cx, CommandId::Paste), None);
    assert!(fx.config.join("gpui-keybindings-version.json").exists());
    let state = state_file(&fx);
    assert_eq!(state.get("keybindings"), None, "no longer kept there");
    assert_eq!(state["bookmarks"], serde_json::json!(["/b"]));

    fs::remove_file(kb_path(&fx)).unwrap();
    let restarted = reloaded(&fx);
    assert!(
        restarted.store.keybindings.is_empty(),
        "a reset, not a re-seed"
    );
}

/// The crash case: the launch that merges the legacy overrides drops them
/// from `gpui-state.json` itself, before any other write, so a reset made
/// after it (here by another shell) survives a crash, even with the stamp
/// file still there.
#[test]
fn the_merging_launch_drops_the_legacy_overrides_before_any_edit() {
    let dir = tempfile::tempdir().unwrap();
    let path = store_path(dir.path());
    fs::write(
        &path,
        r#"{"bookmarks":["/b"],"keybindings":{"edit.copy":"Ctrl+Shift+Y","edit.paste":null}}"#,
    )
    .unwrap();
    fs::write(dir.path().join("gpui-keybindings-version.json"), "1").unwrap();
    drop(AppState::new(Some(path.clone())));
    let state: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(state.get("keybindings"), None);
    assert_eq!(state["bookmarks"], serde_json::json!(["/b"]));
    assert!(dir.path().join("gpui-keybindings-version.json").exists());
    let file = dir.path().join("keybindings.json");
    fs::write(&file, r#"{"$version": 1, "edit.paste": null}"#).unwrap();
    let next = AppState::new(Some(path));
    assert_eq!(
        next.store.keybindings,
        [("edit.paste".to_string(), None)].into(),
        "the reset survives"
    );
}

/// The FileChooser portal reads the profile but never writes
/// `gpui-state.json`: the legacy entry stays for the profile's own instance.
#[test]
fn a_reading_process_never_writes_the_state_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = store_path(dir.path());
    let text = r#"{"keybindings":{"edit.copy":"Ctrl+Shift+Y"}}"#;
    fs::write(&path, text).unwrap();
    let state = AppState::reading(Some(path.clone()));
    assert_eq!(
        state.store.keybindings["edit.copy"].as_deref(),
        Some("Ctrl+Shift+Y")
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
}

/// `keybindingsStore.save`: each change merges only its commands, so a
/// command another shell wrote meanwhile is kept (and adopted); Reset All
/// removes the overrides and never the stamp; a restart reads them back.
#[gpui_kit::test]
fn overrides_round_trip_through_keybindings_json_per_command(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    assert_eq!(
        kb_document(&fx),
        serde_json::json!({"$version": 1}),
        "stamped"
    );
    set_override(cx, &fx, "edit.copy", Some("Ctrl+Shift+Y"));
    set_override(cx, &fx, "edit.paste", None);
    // The WebView writes a command of its own (no watcher event yet).
    let mut other = kb_document(&fx);
    other["navigation.goUp"] = Value::from("Alt+M M");
    fs::write(kb_path(&fx), other.to_string()).unwrap();
    cx.update(|cx| {
        let next = explorer_gpui::domain::keybindings::reset(
            &AppState::get(cx).store.keybindings,
            CommandId::Copy,
        );
        AppState::set_keybindings(cx, next);
    });
    settle(cx, &fx);
    assert_eq!(
        kb_document(&fx),
        serde_json::json!({"$version": 1, "edit.paste": null, "navigation.goUp": "Alt+M M"})
    );
    assert_eq!(
        bound(cx, CommandId::GoUp).as_deref(),
        Some("alt-m m"),
        "adopted"
    );
    assert_eq!(bound(cx, CommandId::Copy).as_deref(), Some("ctrl-c"));
    let restarted = reloaded(&fx);
    assert_eq!(restarted.store.keybindings.get("edit.paste"), Some(&None));
    assert_eq!(
        restarted.store.keybindings.get("navigation.goUp"),
        Some(&Some("Alt+M M".to_string()))
    );
    cx.update(|cx| AppState::set_keybindings(cx, Default::default()));
    settle(cx, &fx);
    assert_eq!(kb_document(&fx), serde_json::json!({"$version": 1}));
}

/// `reloadFromDisk`: an edit by the other shell or by hand rebinds the
/// window's keys at once, and deleting the file resets to the defaults
/// without recreating it.
#[gpui_kit::test]
fn an_edit_or_deletion_of_keybindings_json_applies_live(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(
        kb_path(&fx),
        r#"{"$version": 1, "view.toggleSidebar": "Ctrl+Alt+B", "junk": 7}"#,
    )
    .unwrap();
    kb_changed(cx, &fx);
    assert!(sidebar_shown(cx));
    keys(cx, &fx, "ctrl-b");
    assert!(sidebar_shown(cx), "the old key no longer toggles");
    keys(cx, &fx, "ctrl-alt-b");
    assert!(!sidebar_shown(cx), "the edited key does");
    keys(cx, &fx, "ctrl-alt-b");
    assert!(cx.read(|cx| !AppState::get(cx).store.keybindings.contains_key("junk")));

    fs::remove_file(kb_path(&fx)).unwrap();
    kb_changed(cx, &fx);
    keys(cx, &fx, "ctrl-b");
    assert!(!sidebar_shown(cx), "the default is back");
    assert!(!kb_path(&fx).exists(), "a read never recreates the file");
    // The next change recreates it whole: the seed carries the stamp.
    set_override(cx, &fx, "edit.paste", None);
    assert_eq!(
        kb_document(&fx),
        serde_json::json!({"$version": 1, "edit.paste": null})
    );
}

/// A file that is not a JSON object (at startup or after an edit) keeps the
/// current bindings, shows in the editor and is never written over; a
/// change made meanwhile stays pending and lands once the file is fixed.
/// The old overrides stay in `gpui-state.json` for the next launch.
#[gpui_kit::test]
fn a_malformed_keybindings_json_is_never_written_over(cx: &mut TestAppContext) {
    let fx = fixture_prepared(cx, None, |base| {
        let config = base.join("config");
        fs::write(config.join("keybindings.json"), "{ not json").unwrap();
        fs::write(store_path(&config), r#"{"keybindings":{"edit.copy":"F5"}}"#).unwrap();
    });
    assert_eq!(
        bound(cx, CommandId::Copy).as_deref(),
        Some("ctrl-c"),
        "the defaults"
    );
    assert_eq!(fs::read_to_string(kb_path(&fx)).unwrap(), "{ not json");
    run(cx, &fx, CommandId::OpenKeybindings);
    assert!(
        texts_in(cx, &fx, "keybindings-error")
            .iter()
            .any(|t| t.starts_with("keybindings.json could not be used")),
        "shown in the editor"
    );
    keys(cx, &fx, "escape");
    set_override(cx, &fx, "navigation.goUp", Some("F2"));
    assert_eq!(
        bound(cx, CommandId::GoUp).as_deref(),
        Some("f2"),
        "live here"
    );
    assert_eq!(fs::read_to_string(kb_path(&fx)).unwrap(), "{ not json");
    cx.update(|cx| AppState::update_store(cx, |_| {}));
    assert_eq!(
        state_file(&fx)["keybindings"],
        serde_json::json!({"edit.copy": "F5"})
    );

    fs::write(kb_path(&fx), r#"{"$version": 1, "edit.cut": null}"#).unwrap();
    kb_changed(cx, &fx);
    assert_eq!(
        kb_document(&fx),
        serde_json::json!({"$version": 1, "edit.cut": null, "navigation.goUp": "F2"})
    );
    assert_eq!(bound(cx, CommandId::Cut), None, "the fix is adopted");
    assert_eq!(
        cx.read(|cx| AppState::get(cx).keybindings_error.clone()),
        None
    );

    fs::write(kb_path(&fx), "[1, 2]").unwrap();
    kb_changed(cx, &fx);
    assert_eq!(bound(cx, CommandId::GoUp).as_deref(), Some("f2"), "kept");
    assert!(cx.read(|cx| AppState::get(cx).keybindings_error.is_some()));
    assert_eq!(fs::read_to_string(kb_path(&fx)).unwrap(), "[1, 2]");
}

/// Ledger parity: a file written before the ledger (no stamp) gets exactly
/// the pins the WebView's `migrateKeybindings` writes for it, its own
/// override kept, and the stamp; the next launch pins nothing again.
#[gpui_kit::test]
fn an_unstamped_keybindings_json_gets_the_webviews_pins(cx: &mut TestAppContext) {
    let fx = fixture_prepared(cx, None, |base| {
        fs::write(
            base.join("config").join("keybindings.json"),
            r#"{"view.toggleSidebar": "F9"}"#,
        )
        .unwrap();
    });
    let pinned = serde_json::json!({
        "$version": 1,
        "view.toggleSidebar": "F9",
        "general.openTerminal": "Alt+M T",
        "view.toggleScmPanel": "Alt+M G",
        "view.toggleMillerColumns": "Alt+M E",
        "general.openKeybindings": null,
        "view.switchTheme": null,
        "recent.openRecent": null,
    });
    assert_eq!(kb_document(&fx), pinned);
    assert_eq!(bound(cx, CommandId::ToggleSidebar).as_deref(), Some("f9"));
    let text = fs::read_to_string(kb_path(&fx)).unwrap();
    reloaded(&fx);
    assert_eq!(
        fs::read_to_string(kb_path(&fx)).unwrap(),
        text,
        "not rewritten"
    );
}

/// `ST-R1` (`GitHubReportTokenSetting.svelte`, #1455): Settings → Issue Reports
/// shows whether a GitHub report token is stored, saves and replaces via the
/// credential store, surfaces errors, and removes a saved token.
#[gpui_kit::test]
fn issue_reports_github_token_saves_replaces_and_removes(cx: &mut TestAppContext) {
    use explorer_platform::user_report_github::ReportTokenState;
    use std::cell::RefCell;
    use std::rc::Rc;

    let fx = fixture(cx);
    let stored: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let fail_next: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    cx.update(|cx| {
        let state = cx.global_mut::<AppState>();
        let s = stored.clone();
        state.report_token = Rc::new(move || {
            let s = s.clone();
            Box::pin(async move {
                if s.borrow().is_some() {
                    ReportTokenState::Configured
                } else {
                    ReportTokenState::Absent
                }
            })
        });
        let s = stored.clone();
        let f = fail_next.clone();
        state.report_token_save = Rc::new(move |token| {
            let s = s.clone();
            let f = f.clone();
            Box::pin(async move {
                if let Some(err) = f.borrow_mut().take() {
                    return Err(err);
                }
                *s.borrow_mut() = Some(token);
                Ok(())
            })
        });
        let s = stored.clone();
        state.report_token_clear = Rc::new(move || {
            let s = s.clone();
            Box::pin(async move {
                *s.borrow_mut() = None;
                Ok(())
            })
        });
    });

    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "github token");
    assert!(
        texts_in(cx, &fx, "setting-github-report-token-status")
            .iter()
            .any(|t| t.contains("No token saved")),
        "absent status shown"
    );
    assert!(
        texts_in(cx, &fx, "setting-github-report-token-save")
            .iter()
            .any(|t| t == "Save"),
        "Save button shown when absent"
    );

    // Failure surfaces inline error without clearing draft.
    *fail_next.borrow_mut() = Some("Keyring locked".into());
    click(cx, &fx, "setting-github-report-token-input");
    type_text(cx, &fx, "ghp_secret_123");
    click(cx, &fx, "setting-github-report-token-save");
    assert!(
        texts_in(cx, &fx, "setting-github-report-token-error")
            .iter()
            .any(|t| t == "Keyring locked"),
        "save error shown inline"
    );
    assert_eq!(stored.borrow().as_deref(), None);

    // Retry succeeds -> Configured state, button switches to Replace, token never drawn.
    click(cx, &fx, "setting-github-report-token-save");
    assert_eq!(stored.borrow().as_deref(), Some("ghp_secret_123"));
    assert!(
        texts_in(cx, &fx, "setting-github-report-token-status")
            .iter()
            .any(|t| t.contains("A token is saved")),
        "configured status shown"
    );
    assert!(
        texts_in(cx, &fx, "setting-github-report-token-save")
            .iter()
            .any(|t| t == "Replace"),
        "Replace button shown when configured"
    );

    // Remove clears credential store back to Absent.
    click(cx, &fx, "setting-github-report-token-remove");
    assert_eq!(stored.borrow().as_deref(), None);
    assert!(
        texts_in(cx, &fx, "setting-github-report-token-status")
            .iter()
            .any(|t| t.contains("No token saved")),
        "absent status restored after Remove"
    );
}

/// #2110 (`reloadFromDisk` keeps this window's `showPreviewPane`): a
/// `settings.json` edit from outside shows or hides the preview in no open
/// window, while the next window starts from the file.
#[gpui_kit::test]
fn an_outside_edit_of_the_preview_pane_leaves_open_windows_alone(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, Some(r#"{"showPreviewPane": false}"#));
    let shown = |cx: &mut TestAppContext, h: AnyWindowHandle| {
        cx.update_window(h, |_, w, _| w.try_find("preview-dock").is_some())
            .unwrap()
    };
    assert!(!shown(cx, fx.handle));
    fs::write(
        fx.config.join("settings.json"),
        r#"{"showPreviewPane": true}"#,
    )
    .unwrap();
    cx.update(AppState::reload_settings);
    settle(cx, &fx);
    assert!(
        cx.read(|cx| AppState::get(cx).settings.show_preview_pane),
        "the file's value is adopted"
    );
    assert!(!shown(cx, fx.handle), "the open window keeps its own");

    cx.dispatch_action(fx.handle, Run::keys(CommandId::NewWindow));
    let child = cx
        .windows()
        .into_iter()
        .find(|h| *h != fx.handle)
        .expect("a new window");
    common::settle(cx, child, 3);
    assert!(shown(cx, child), "a new window starts from the file");
}

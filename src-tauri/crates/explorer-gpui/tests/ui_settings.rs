//! Headless UI tests for the Settings dialog, the Keyboard Shortcuts editor
//! and the shortcut cheatsheet. Each test drives the real window and asserts
//! what the user would see change: the listing, the theme, which key runs
//! which command, and what survives a restart (a fresh `AppState` over the
//! same files).

mod common;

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
    SharedString, TestAppContext, WindowBounds, WindowOptions,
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
    explorer_gpui::domain::wire::to_wire(p)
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
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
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
    let config_watch = ManualConfigWatcher::default();
    let store = store_path(&config);
    if platform_watch {
        // The watcher's threads wake the test scheduler.
        cx.executor().allow_parking();
    }
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(Some(store));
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
    cx.dispatch_action(fx.handle, Run(id));
    settle(cx, fx);
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: &str) {
    let id = ElementId::from(SharedString::from(id.to_string()));
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    settle(cx, fx);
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
    fx.ws.read_with(cx, |ws, _| {
        ws.overlay().map(|o| match o {
            Overlay::Settings(_) => "settings",
            Overlay::Keybindings(_) => "keybindings",
            Overlay::Cheatsheet(_) => "cheatsheet",
            Overlay::ContentSearch(_) => "content-search",
            Overlay::Recovery(_) => "recovery",
            Overlay::OpenWith(_) => "open-with",
            Overlay::About(_) => "about",
            Overlay::Report(_) => "report",
            Overlay::AiSuggest(_) => "ai-suggest",
            Overlay::Plugins(_) => "plugins",
            Overlay::Jobs(_) => "jobs",
            Overlay::ImageJob(_) => "image-job",
            Overlay::ImageEditor(_) => "image-editor",
        })
    })
}

fn settings_file(fx: &Fixture) -> Value {
    serde_json::from_slice(&fs::read(fx.config.join("settings.json")).unwrap()).unwrap()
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
fn assert_rows_span_and_align(
    cx: &mut TestAppContext,
    fx: &Fixture,
    container: &str,
    rows: &[(String, String)],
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
        widths.windows(2).all(|w| (w[0] - w[1]).abs() < px(1.)),
        "control columns share a width: {widths:?}"
    );
}

// ── Settings dialog ───────────────────────────────────────────────────────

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
    assert!(exists(cx, &fx, "setting-theme"));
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

    // The palette's key, pressed in the dialog, replaces it: one modal at a time.
    keys(cx, &fx, "ctrl-shift-p");
    assert!(
        fx.ws.read_with(cx, |ws, _| ws.picker().is_some()),
        "the palette opened"
    );
    assert_eq!(overlay(cx, &fx), None, "and the dialog closed");
    assert!(!exists(cx, &fx, "settings"));
}

#[gpui_kit::test]
fn theme_and_zoom_rows_restyle_the_window_and_persist(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    assert!(!cx.read(|cx| Tokens::get(cx).t.dark));
    click(cx, &fx, "setting-opt-theme-dark");
    assert!(
        cx.read(|cx| Tokens::get(cx).t.dark),
        "the window turns dark"
    );
    click(cx, &fx, "setting-inc-zoom");
    assert_eq!(cx.read(|cx| Tokens::get(cx).scale), 1.1);
    assert_eq!(texts_in(cx, &fx, "setting-value-zoom"), ["110"]);
    let file = settings_file(&fx);
    assert_eq!(file["theme"], Value::from("dark"));
    assert_eq!(file["zoomLevel"], Value::from(110));
    // System follows the window's appearance (light in the test platform).
    click(cx, &fx, "setting-opt-theme-system");
    assert!(!cx.read(|cx| Tokens::get(cx).t.dark));
    let restarted = reloaded(&fx).settings;
    assert_eq!(
        (restarted.theme.as_str(), restarted.zoom_level),
        ("system", 110)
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

#[gpui_kit::test]
fn default_view_applies_to_new_tabs(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "default view");
    click(cx, &fx, "setting-opt-default-view-tiles");
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    run(cx, &fx, CommandId::NewTab);
    let view = fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).state.view);
    assert_eq!(view, ViewMode::Tiles);
    assert_eq!(settings_file(&fx)["viewMode"], Value::from("tiles"));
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
    type_text(cx, &fx, "recent items");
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
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "address bar");
    click(cx, &fx, "setting-toggle-show-address-bar");
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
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
    click(cx, &fx, "setting-opt-theme-light");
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

#[gpui_kit::test]
fn legacy_gpui_state_settings_move_into_settings_json(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        store_path(&config),
        r#"{"settings":{"showHidden":true,"zoomLevel":120},"bookmarks":["/b"]}"#,
    )
    .unwrap();
    let state = cx.update(|_| AppState::new(Some(store_path(&config))));
    assert!(state.settings.show_hidden && state.settings.zoom_level == 120);
    let settings: Value =
        serde_json::from_slice(&fs::read(config.join("settings.json")).unwrap()).unwrap();
    assert_eq!(settings["showHidden"], Value::Bool(true));
    let store = fs::read_to_string(store_path(&config)).unwrap();
    assert!(!store.contains("showHidden"), "moved, not copied: {store}");
    assert!(store.contains("/b"), "bookmarks kept");

    // With a settings.json that cannot be read, nothing moves and nothing
    // is lost: the old settings stay until the file is usable.
    let other = dir.path().join("other");
    fs::create_dir_all(&other).unwrap();
    fs::write(store_path(&other), r#"{"settings":{"showHidden":true}}"#).unwrap();
    fs::write(other.join("settings.json"), "{broken").unwrap();
    cx.update(|_| AppState::new(Some(store_path(&other))));
    assert_eq!(
        fs::read_to_string(other.join("settings.json")).unwrap(),
        "{broken"
    );
    let store = fs::read_to_string(store_path(&other)).unwrap();
    assert!(
        store.contains("showHidden"),
        "legacy settings kept: {store}"
    );
}

/// The WebView's settings open at its first section, AI (language
/// models); the parity report found GPUI opening at Appearance. Without a
/// text service (this fixture's state refuses one) the editor says so and
/// offers a retry; `tests/ui_language_models.rs` covers the editor itself.
#[gpui_kit::test]
fn settings_open_at_the_ai_section_first(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    let ai = bounds(cx, &fx, "settings-section-ai").expect("the AI section");
    let appearance = bounds(cx, &fx, "settings-section-appearance").expect("Appearance");
    assert!(
        ai.bottom() <= appearance.top(),
        "AI comes first: {ai:?} / {appearance:?}"
    );
    let texts = texts_in(cx, &fx, "settings-section-ai");
    for t in [
        "AI",
        "Language models",
        "Language models are not available in this build",
        "Retry loading",
    ] {
        assert!(texts.contains(&t.to_string()), "{t} in {texts:?}");
    }
}

#[gpui_kit::test]
fn settings_rows_span_the_dialog_and_controls_align(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    let rows: Vec<(String, String)> = [
        "theme",
        "zoom",
        "show-sidebar",
        "show-address-bar",
        "show-status-bar",
        "nav-back",
    ]
    .iter()
    .map(|id| (format!("setting-{id}"), format!("setting-control-{id}")))
    .collect();
    assert_rows_span_and_align(cx, &fx, "settings-body", &rows);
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
        Some(Overlay::Keybindings(v)) => v.read(cx).query().to_string(),
        _ => panic!("the keybinding editor is not open"),
    })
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

    assert_eq!(
        state_file(&fx)["keybindings"]["edit.copy"],
        Value::from("Ctrl+Shift+Y")
    );
    let restarted = reloaded(&fx);
    assert_eq!(
        restarted.store.keybindings.get("edit.copy"),
        Some(&Some("Ctrl+Shift+Y".to_string())),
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
    assert_eq!(state_file(&fx)["keybindings"]["edit.paste"], Value::Null);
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

    record(cx, &fx, "edit.copy", false);
    keys(cx, &fx, "ctrl-k");
    assert_eq!(shown_shortcut(cx, &fx, "edit.copy"), ["Ctrl+K"]);
    click(cx, &fx, "kb-reset-edit.copy");
    assert_eq!(shown_shortcut(cx, &fx, "edit.copy"), ["Ctrl+C"]);
    assert!(!exists(cx, &fx, "kb-reset-edit.copy"));

    // Both rows match the "copy" filter.
    let other_default = shown_shortcut(cx, &fx, "pane.copyToOther");
    record(cx, &fx, "edit.copy", false);
    keys(cx, &fx, "ctrl-k");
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

#[gpui_kit::test]
fn settings_links_to_the_editor_and_editor_rows_align(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    type_text(cx, &fx, "keyboard");
    click(cx, &fx, "settings-open-keybindings");
    assert_eq!(overlay(cx, &fx), Some("keybindings"));
    let rows: Vec<(String, String)> = [
        "navigation.focusAddressBar",
        "navigation.goBack",
        "navigation.goForward",
        "navigation.goUp",
    ]
    .iter()
    .map(|k| (format!("kb-row-{k}"), format!("kb-controls-{k}")))
    .collect();
    assert_rows_span_and_align(cx, &fx, "kb-list", &rows);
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
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom));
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
    assert!(
        (columns[0].size.width - (card.size.width - px(50.))).abs() < px(1.),
        "the column spans the card inside 24px padding and the 1px stroke: {columns:?}"
    );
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
    assert!(
        !exists(cx, &fx, "setting-layout-reset"),
        "nothing left to reset"
    );
}

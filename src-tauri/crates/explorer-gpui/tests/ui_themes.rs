//! Headless UI tests for colour themes (`e2e/theme-picker.spec.ts`,
//! `theme-duplicate-id.spec.ts`, `user-theme-stylesheet.spec.ts`,
//! `config-autoreload.spec.ts` for themes, and the terminal's #261 cases).
//! Themes come from the WebView's own CSS; assertions read the colours the
//! window draws with (`Tokens`) and the saved `settings.json`.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::theme::Rgba;
use explorer_gpui::model::config_watch::ManualConfigWatcher;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::theme::Tokens;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, SharedString,
    TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    config: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    config_watch: ManualConfigWatcher,
}

fn s(p: &Path) -> String {
    explorer_gpui::domain::wire::to_wire(p)
}

/// `user_themes`: `(file name, css)` in `<config>/themes/` before start.
fn fixture_with(cx: &mut TestAppContext, user_themes: &[(&str, &str)]) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let base = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let root = base.join("files");
    let config = base.join("config");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(config.join("themes")).unwrap();
    for (name, css) in user_themes {
        fs::write(config.join("themes").join(name), css).unwrap();
    }
    let start = s(&root);
    let config_watch = ManualConfigWatcher::default();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(Some(config.join("gpui-state.json")));
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.config_watcher = Rc::new(config_watch.clone());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1200.), px(650.)),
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
        config,
        handle,
        ws,
        config_watch,
    };
    settle(cx, &fx);
    fx
}

fn fixture(cx: &mut TestAppContext) -> Fixture {
    fixture_with(cx, &[])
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

fn open_picker(cx: &mut TestAppContext, fx: &Fixture) {
    cx.dispatch_action(fx.handle, Run::keys(CommandId::SwitchTheme));
    settle(cx, fx);
    assert!(picker_open(cx, fx), "the picker opened");
}

fn picker_open(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    fx.ws.read_with(cx, |ws, _| ws.theme_picker().is_some())
}

/// The accent the window draws with now.
fn accent(cx: &mut TestAppContext) -> Rgba {
    cx.read(|cx| Tokens::get(cx).t.accent)
}

fn background(cx: &mut TestAppContext) -> Rgba {
    cx.read(|cx| Tokens::get(cx).t.background)
}

fn saved_theme(fx: &Fixture) -> Option<String> {
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(fx.config.join("settings.json")).ok()?).ok()?;
    json.get("theme")?.as_str().map(str::to_string)
}

fn selected(cx: &mut TestAppContext, fx: &Fixture) -> Option<String> {
    let picker = fx.ws.read_with(cx, |ws, _| ws.theme_picker())?;
    picker.read_with(cx, |p, _| p.selected_id())
}

fn texts_in(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Vec<String> {
    let want = gpui_kit::ElementId::from(SharedString::from(id.to_string()));
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

const NORD_ACCENT: Rgba = Rgba(0x88, 0xc0, 0xd0, 255);

#[gpui_kit::test]
fn committing_a_theme_applies_it_on_the_first_attempt_and_saves_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let light = accent(cx);
    open_picker(cx, &fx);
    type_text(cx, &fx, "aurora");
    keys(cx, &fx, "enter");
    assert!(!picker_open(cx, &fx), "closed");
    assert_eq!(saved_theme(&fx).as_deref(), Some("aurora"));
    let aurora = accent(cx);
    assert_ne!(aurora, light, "drawn in Aurora");
    // A second, different commit also lands first time (#251).
    open_picker(cx, &fx);
    type_text(cx, &fx, "ocean");
    keys(cx, &fx, "enter");
    assert_eq!(saved_theme(&fx).as_deref(), Some("ocean-blue"));
    assert_ne!(accent(cx), aurora);
    let ocean = cx.read(|cx| AppState::get(cx).themes.tokens("ocean-blue", false));
    assert_eq!(cx.read(|cx| Tokens::get(cx).t), ocean);
}

#[gpui_kit::test]
fn arrows_preview_live_and_escape_reverts_to_the_saved_theme(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let saved = cx.read(|cx| Tokens::get(cx).t);
    open_picker(cx, &fx);
    assert_eq!(
        selected(cx, &fx).as_deref(),
        Some("light"),
        "opens on the active theme"
    );
    keys(cx, &fx, "down");
    keys(cx, &fx, "down");
    assert_eq!(selected(cx, &fx).as_deref(), Some("tahoe"));
    let tahoe = cx.read(|cx| AppState::get(cx).themes.tokens("tahoe", false));
    assert_eq!(cx.read(|cx| Tokens::get(cx).t), tahoe, "previewed live");
    keys(cx, &fx, "escape");
    assert!(!picker_open(cx, &fx));
    assert_eq!(cx.read(|cx| Tokens::get(cx).t), saved, "reverted");
    assert_eq!(
        cx.read(|cx| AppState::get(cx).settings.theme.clone()),
        "light"
    );
}

#[gpui_kit::test]
fn page_keys_move_five_rows_clamp_and_preview(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_picker(cx, &fx);
    keys(cx, &fx, "pageup");
    assert_eq!(selected(cx, &fx).as_deref(), Some("light"));
    keys(cx, &fx, "pagedown");
    assert_eq!(selected(cx, &fx).as_deref(), Some("hacker"));
    let hacker = cx.read(|cx| AppState::get(cx).themes.tokens("hacker", false));
    assert_eq!(accent(cx), hacker.accent);
    keys(cx, &fx, "pagedown");
    assert_eq!(selected(cx, &fx).as_deref(), Some("nord"));
    assert_eq!(accent(cx), NORD_ACCENT);
    keys(cx, &fx, "pagedown");
    assert_eq!(
        selected(cx, &fx).as_deref(),
        Some("gruvbox"),
        "clamped at the end"
    );
    keys(cx, &fx, "pageup");
    assert_eq!(selected(cx, &fx).as_deref(), Some("desert"));
    keys(cx, &fx, "pageup pageup pagedown enter");
    assert_eq!(saved_theme(&fx).as_deref(), Some("hacker"));
}

#[gpui_kit::test]
fn filtering_pages_within_matches_and_an_empty_result_stays_usable(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_picker(cx, &fx);
    type_text(cx, &fx, "light");
    let names = fx
        .ws
        .read_with(cx, |ws, cx| ws.theme_picker().unwrap().read(cx).names());
    assert_eq!(names, ["Light", "Solarized Light"]);
    keys(cx, &fx, "pagedown");
    assert_eq!(selected(cx, &fx).as_deref(), Some("solarized-light"));
    cx.update_window(fx.handle, |_, w, cx| {
        let picker = fx.ws.read(cx).theme_picker().unwrap();
        let input = picker.read(cx).input.clone();
        input.update(cx, |i, cx| i.set_value("no-matching-theme", w, cx));
    })
    .unwrap();
    type_text(cx, &fx, "x");
    keys(cx, &fx, "pagedown pageup");
    assert_eq!(selected(cx, &fx), None);
    assert_eq!(
        texts_in(cx, &fx, "theme-picker-empty"),
        ["No themes match your filter"]
    );
    keys(cx, &fx, "escape");
    assert!(!picker_open(cx, &fx));
    assert_eq!(
        accent(cx),
        cx.read(|cx| AppState::get(cx).themes.tokens("light", false))
            .accent
    );
}

const DUP_A: &str = r#"[data-theme="dup-test"] { --theme-name: "Dup First"; --background-solid: #111111; --divider: #222222; --accent: #333333; }"#;
const DUP_B: &str = r#"[data-theme="dup-test"] { --theme-name: "Dup Override"; --background-solid: #111111; --divider: #222222; --accent: #444444; }"#;

#[gpui_kit::test]
fn a_duplicated_theme_id_lists_once_with_the_last_definition_winning(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, &[("a-dup.css", DUP_A), ("b-dup.css", DUP_B)]);
    open_picker(cx, &fx);
    type_text(cx, &fx, "Dup");
    let names = fx
        .ws
        .read_with(cx, |ws, cx| ws.theme_picker().unwrap().read(cx).names());
    assert_eq!(names, ["Dup Override"]);
    keys(cx, &fx, "enter");
    assert_eq!(accent(cx), Rgba(0x44, 0x44, 0x44, 255));
    assert_eq!(background(cx), Rgba(0x11, 0x11, 0x11, 255));
    // No soft-lock: a global shortcut still works.
    keys(cx, &fx, "ctrl-p");
    assert!(fx.ws.read_with(cx, |ws, _| ws.picker().is_some()));
}

const MINE: &str = r#"
[data-theme="mine"] {
  color-scheme: dark;
  --theme-name: "Mine";
  --theme-description: "My own";
  --accent: #ff8800;
  --background-solid: #101418;
}
"#;

#[gpui_kit::test]
fn a_user_theme_paints_is_listed_and_persists_across_a_restart(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, &[("mine.css", MINE)]);
    open_picker(cx, &fx);
    type_text(cx, &fx, "mine");
    keys(cx, &fx, "enter");
    assert_eq!(accent(cx), Rgba(0xff, 0x88, 0x00, 255));
    assert_eq!(background(cx), Rgba(0x10, 0x14, 0x18, 255));
    assert!(cx.read(|cx| Tokens::get(cx).t.dark), "its colour scheme");
    // A new app over the same config draws it before its first frame.
    let state = cx.update(|_| AppState::new(Some(fx.config.join("gpui-state.json"))));
    let mut state = state;
    state.load_user_themes_now();
    assert_eq!(state.settings.theme, "mine");
    assert_eq!(
        state.themes.tokens(&state.settings.theme, false).accent,
        Rgba(0xff, 0x88, 0x00, 255)
    );
}

#[gpui_kit::test]
fn editing_or_removing_the_active_user_theme_redraws_live(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, &[("mine.css", MINE)]);
    cx.update(|cx| AppState::update_settings(cx, |s| s.theme = "mine".into()));
    settle(cx, &fx);
    assert_eq!(accent(cx), Rgba(0xff, 0x88, 0x00, 255));
    fs::write(
        fx.config.join("themes/mine.css"),
        MINE.replace("#ff8800", "#00aa55"),
    )
    .unwrap();
    assert_eq!(fx.config_watch.changed("themes/mine.css"), 1);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert_eq!(accent(cx), Rgba(0x00, 0xaa, 0x55, 255), "the edit applies");
    // Removed: the saved id no longer exists, so the first theme draws
    // (`resolveThemeId`) and the saved choice is kept for its return.
    fs::remove_file(fx.config.join("themes/mine.css")).unwrap();
    fx.config_watch.changed("themes/mine.css");
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert_eq!(
        cx.read(|cx| Tokens::get(cx).t),
        cx.read(|cx| AppState::get(cx).themes.tokens("light", false))
    );
    assert_eq!(saved_theme(&fx).as_deref(), Some("mine"));
}

#[gpui_kit::test]
fn a_burst_of_theme_edits_ends_on_the_last_version(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, &[("mine.css", MINE)]);
    cx.update(|cx| AppState::update_settings(cx, |s| s.theme = "mine".into()));
    settle(cx, &fx);
    for (i, colour) in ["#000001", "#000002", "#000003"].iter().enumerate() {
        fs::write(
            fx.config.join("themes/mine.css"),
            MINE.replace("#ff8800", colour),
        )
        .unwrap();
        fx.config_watch.changed("themes/mine.css");
        // Let some reloads start before the next edit.
        if i == 1 {
            cx.executor().advance_clock(Duration::from_millis(200));
            cx.run_until_parked();
        }
    }
    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, &fx);
    assert_eq!(accent(cx), Rgba(0, 0, 3, 255));
}

#[gpui_kit::test]
fn the_terminal_palette_follows_previews_and_commits(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let palette = |cx: &mut TestAppContext| cx.read(ui::terminal::TerminalPanel::palette);
    let before = palette(cx);
    open_picker(cx, &fx);
    type_text(cx, &fx, "nord");
    let previewed = palette(cx);
    assert_ne!(
        previewed.background, before.background,
        "the preview recolours it"
    );
    assert_eq!(previewed.ansi[4], NORD_ACCENT, "blue is the theme's accent");
    keys(cx, &fx, "escape");
    assert_eq!(palette(cx), before, "and the revert");
    cx.update(|cx| AppState::update_settings(cx, |s| s.theme = "nord".into()));
    settle(cx, &fx);
    assert_eq!(palette(cx), previewed, "a committed theme applies");
}

/// A user-theme reload landing while the picker previews keeps the
/// preview on screen, and Escape still returns to the saved theme.
#[gpui_kit::test]
fn a_theme_reload_during_a_preview_keeps_the_preview_and_the_saved_theme(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, &[("mine.css", MINE)]);
    let saved = cx.read(|cx| Tokens::get(cx).t);
    open_picker(cx, &fx);
    keys(cx, &fx, "down down");
    assert_eq!(selected(cx, &fx).as_deref(), Some("tahoe"));
    let tahoe = cx.read(|cx| AppState::get(cx).themes.tokens("tahoe", false));
    fs::write(
        fx.config.join("themes/mine.css"),
        MINE.replace("#ff8800", "#00aa55"),
    )
    .unwrap();
    fx.config_watch.changed("themes/mine.css");
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert_eq!(
        cx.read(|cx| AppState::get(cx).themes.tokens("mine", false).accent),
        Rgba(0x00, 0xaa, 0x55, 255),
        "the catalog reloaded"
    );
    assert_eq!(cx.read(|cx| Tokens::get(cx).t), tahoe, "the preview stays");
    keys(cx, &fx, "escape");
    assert_eq!(cx.read(|cx| Tokens::get(cx).t), saved, "and reverts");
}

/// `e2e/interaction-theme-controls.spec.ts`: custom theme controls remain
/// keyboard-operable in a narrow 480x640 window, and the selected picker row
/// draws in the previewed theme's `--accent` background and `--text-on-accent`
/// foreground.
#[gpui_kit::test]
fn custom_theme_controls_stay_keyboard_operable_in_a_narrow_window(cx: &mut TestAppContext) {
    const CUSTOM: &str = r#"
[data-theme="keyboard-custom"] {
  color-scheme: dark;
  --theme-name: "Keyboard Custom";
  --theme-description: "Interaction test";
  --background-solid: #17141f;
  --divider: #312943;
  --text-primary: #f7efff;
  --text-secondary: #d7c8e8;
  --text-tertiary: #aa96bf;
  --text-on-accent: #160f1d;
  --accent: #e4a8ff;
  --surface-stroke: #57466b;
}
"#;
    let dir = tempfile::tempdir().unwrap();
    let base = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let root = base.join("files");
    let config = base.join("config");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(config.join("themes")).unwrap();
    fs::write(config.join("themes/keyboard-custom.css"), CUSTOM).unwrap();
    let start = s(&root);
    let config_watch = ManualConfigWatcher::default();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(Some(config.join("gpui-state.json")));
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.config_watcher = Rc::new(config_watch.clone());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(480.), px(640.)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, move |w, cx| {
            cx.new(|cx| WorkspaceView::new(start, w, cx))
        })
        .expect("window")
    });
    let fx = Fixture {
        _dir: dir,
        config,
        handle,
        ws,
        config_watch,
    };
    settle(cx, &fx);

    open_picker(cx, &fx);
    let dialog_bounds = cx
        .update_window(fx.handle, |_, w, _| w.find("theme-picker").bounds())
        .unwrap();
    assert!(f32::from(dialog_bounds.left()) >= 0.0);
    assert!(f32::from(dialog_bounds.right()) <= 480.0);

    type_text(cx, &fx, "Keyboard Custom");
    keys(cx, &fx, "down");
    assert_eq!(selected(cx, &fx).as_deref(), Some("keyboard-custom"));

    // Tokens reflect the live previewed custom theme.
    let tk = cx.read(|cx| Tokens::get(cx).t);
    assert_eq!(tk.accent, Rgba(0xe4, 0xa8, 0xff, 255));
    assert_eq!(tk.text_on_accent, Rgba(0x16, 0x0f, 0x1d, 255));

    // The selected option row paints in --accent (not the 8% selection wash).
    let row_bounds = cx
        .update_window(fx.handle, |_, w, _| {
            w.find("theme-option-selected").bounds()
        })
        .unwrap();
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    let painted_bg = quads
        .into_iter()
        .rev()
        .find(|q| {
            let qb = q.bounds;
            (qb.origin.x.0 / scale - f32::from(row_bounds.left())).abs() < 1.0
                && (qb.origin.y.0 / scale - f32::from(row_bounds.top())).abs() < 1.0
                && (qb.size.width.0 / scale - f32::from(row_bounds.size.width)).abs() < 1.0
                && q.background.as_solid().is_some_and(|c| c.a > 0.01)
        })
        .and_then(|q| q.background.as_solid())
        .map(|c| {
            let rgba = c.to_rgb();
            Rgba(
                (rgba.r * 255.0).round() as u8,
                (rgba.g * 255.0).round() as u8,
                (rgba.b * 255.0).round() as u8,
                (rgba.a * 255.0).round() as u8,
            )
        });
    assert!(f32::from(row_bounds.right()) <= 480.0);
    assert_eq!(
        painted_bg,
        Some(Rgba(0xe4, 0xa8, 0xff, 255)),
        "selected row paints --accent"
    );

    keys(cx, &fx, "enter");
    assert!(!picker_open(cx, &fx));
    assert_eq!(saved_theme(&fx).as_deref(), Some("keyboard-custom"));
}

/// `C:cbd66be53`: ThemePicker scroll follows keyboard selection so the
/// highlighted row stays within the list's visible viewport.
#[gpui_kit::test]
fn theme_picker_scroll_follows_keyboard_selection(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_picker(cx, &fx);
    // Navigate down to the bottom of the 12 built-in themes (past the 400px max_h).
    for _ in 0..11 {
        keys(cx, &fx, "down");
    }
    assert_eq!(selected(cx, &fx).as_deref(), Some("gruvbox"));
    let (list_bounds, row_bounds) = cx
        .update_window(fx.handle, |_, w, _| {
            (
                w.find("theme-picker-list").bounds(),
                w.find("theme-option-selected").bounds(),
            )
        })
        .unwrap();
    assert!(
        f32::from(row_bounds.top()) >= f32::from(list_bounds.top()) - 1.0
            && f32::from(row_bounds.bottom()) <= f32::from(list_bounds.bottom()) + 1.0,
        "selected row {row_bounds:?} must be inside visible list {list_bounds:?}"
    );
    // And opening on a bottom theme scrolls to it right away.
    keys(cx, &fx, "enter");
    open_picker(cx, &fx);
    assert_eq!(selected(cx, &fx).as_deref(), Some("gruvbox"));
    let (list_bounds, row_bounds) = cx
        .update_window(fx.handle, |_, w, _| {
            (
                w.find("theme-picker-list").bounds(),
                w.find("theme-option-selected").bounds(),
            )
        })
        .unwrap();
    assert!(
        f32::from(row_bounds.top()) >= f32::from(list_bounds.top()) - 1.0
            && f32::from(row_bounds.bottom()) <= f32::from(list_bounds.bottom()) + 1.0,
        "initial selection {row_bounds:?} must scroll into visible list {list_bounds:?}"
    );
}

/// `e2e/theme-from-image.spec.ts` + `RM-36`: right-clicking a single image
/// offers "Create Theme from Image" in the AI submenu, runs the platform's
/// median-cut palette extractor, writes `<themes_dir>/img-<name>.css`,
/// applies the generated theme live, and "Create Theme from Wallpaper"
/// explains when no wallpaper is configured.
#[gpui_kit::test]
fn theme_from_image_generates_writes_and_applies_a_theme(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let img_path = fx.config.parent().unwrap().join("files/sunset.png");
    let mut buf = image::RgbImage::new(32, 32);
    for (x, y, px) in buf.enumerate_pixels_mut() {
        *px = if x < 8 && y < 8 {
            image::Rgb([0xd9, 0x85, 0x00])
        } else {
            image::Rgb([0x1a, 0x22, 0x33])
        };
    }
    buf.save(&img_path).unwrap();
    let img_wire = s(&img_path);

    let ai_items = cx.read(|cx| {
        AppState::get(cx).plugins.menu_actions(
            explorer_gpui::domain::contributions::MenuGroup::Ai,
            &[(img_wire.clone(), false)],
        )
    });
    assert!(
        ai_items.iter().any(|(_, l)| l == "Create Theme from Image"),
        "AI submenu must offer Create Theme from Image: {ai_items:?}"
    );

    let inv = ui::plugins::Invocation {
        folder: s(&fx.config.parent().unwrap().join("files")),
        selection: vec![(img_wire.clone(), false)],
        workspace: fx.ws.downgrade(),
    };
    let ok = cx
        .update_window(fx.handle, |_, w, cx| {
            ui::plugins::run("theme-from-image.create", &inv, w, cx)
        })
        .unwrap();
    assert!(ok);
    settle(cx, &fx);

    assert_eq!(saved_theme(&fx).as_deref(), Some("img-sunset"));
    assert!(fx.config.join("themes/img-sunset.css").is_file());
    let applied = cx.read(|cx| Tokens::get(cx).t);
    assert!(applied.dark, "dominant dark navy produces a dark theme");
    // Vibrant orange block drives the accent (high R, medium G, low B).
    assert!(
        applied.accent.0 > 180 && applied.accent.1 > 90 && applied.accent.2 < 60,
        "expected orange accent from image, got {:?}",
        applied.accent
    );
    let all_texts: Vec<String> = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .map(|t| t.text().to_string())
                .collect()
        })
        .unwrap();
    assert!(
        all_texts
            .iter()
            .any(|t| t.contains("Theme \"sunset\" created and applied")),
        "toast shown: {all_texts:?}"
    );

    // Create Theme from Wallpaper without a configured wallpaper explains itself.
    let ok = cx
        .update_window(fx.handle, |_, w, cx| {
            ui::plugins::run("theme-from-image.fromWallpaper", &inv, w, cx)
        })
        .unwrap();
    assert!(ok);
    settle(cx, &fx);
    let all_texts: Vec<String> = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .map(|t| t.text().to_string())
                .collect()
        })
        .unwrap();
    assert!(
        all_texts.iter().any(|t| t.contains("No wallpaper set")),
        "wallpaper toast shown: {all_texts:?}"
    );
}

/// `e2e/theme-from-image-selection.spec.ts`: hides "Create Theme from Image"
/// for non-images, directories, multi-selection, and virtual images.
#[gpui_kit::test]
fn theme_from_image_is_hidden_for_non_images_multi_selection_and_virtual_paths(
    cx: &mut TestAppContext,
) {
    use explorer_gpui::domain::contributions::MenuGroup;
    let _fx = fixture(cx);
    let offered = |sel: &[(String, bool)]| {
        cx.read(|cx| {
            AppState::get(cx)
                .plugins
                .menu_actions(MenuGroup::Ai, sel)
                .into_iter()
                .any(|(_, label)| label == "Create Theme from Image")
        })
    };
    assert!(!offered(&[("/home/user/Documents/notes.md".into(), false)]));
    assert!(!offered(&[("/home/user/Pictures".into(), true)]));
    assert!(!offered(&[
        ("/home/user/Pictures/photo1.jpg".into(), false),
        ("/home/user/Pictures/photo2.jpg".into(), false),
    ]));
    assert!(!offered(&[("demo://theme-source.png".into(), false)]));
    assert!(!offered(&[("trash://deleted.png".into(), false)]));
    assert!(offered(&[("/home/user/Pictures/photo1.jpg".into(), false)]));
}

/// `PX2-N17`: the theme picker opens `15vh` down, a viewport unit the
/// WebView's CSS zoom scales too (run `2026-12-11-013409`: y210 in a
/// 1000px window at 140%, where the shell drew y150); its input follows
/// the palette emoji (`.search-prefix`, `ThemePicker.svelte:170`) 8px on,
/// and each row is 10px padding round a 14px and a 12px line on the
/// page's 1.5 line height, 2px apart (`.theme-info { gap: 2px }`): 61px.
/// Held to the layout invariants at each width and zoom.
#[gpui_kit::test]
fn the_theme_picker_opens_fifteen_zoomed_vh_down_with_its_emoji(cx: &mut TestAppContext) {
    use common::layout::{self, Axis, Rect, Role};
    let fx = fixture(cx);
    for zoom in [100f32, 140.] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        settle(cx, &fx);
        let scale = zoom / 100.;
        for (w, h) in [(1600f32, 1000f32), (800., 700.)] {
            gpui_kit::VisualTestContext::from_window(fx.handle, cx)
                .simulate_resize(size(px(w), px(h)));
            settle(cx, &fx);
            open_picker(cx, &fx);
            let context = format!("{w}x{h} at {zoom}%");
            let (card, prefix, input, row) = cx
                .update_window(fx.handle, |_, win, _| {
                    (
                        Rect::of(win.find("theme-picker").bounds()),
                        Rect::of(win.find("theme-picker-prefix").bounds()),
                        Rect::of(win.find("theme-picker-input").bounds()),
                        Rect::of(win.find("theme-option-selected").bounds()),
                    )
                })
                .unwrap();
            let top = h * 0.15 * scale;
            assert!(
                (card.y0 - top).abs() <= 1.,
                "{context}: the card's top {} is 15vh zoomed ({top})",
                card.y0
            );
            assert_eq!(
                texts_in(cx, &fx, "theme-picker-prefix"),
                [explorer_gpui::ui::theme_picker::PREFIX],
                "{context}: the palette emoji"
            );
            assert!(prefix.width() > 0., "{context}: the emoji takes room");
            assert!(
                (input.x0 - (prefix.x1 + 8. * scale)).abs() <= 1.,
                "{context}: the input starts 8px after the emoji: {input:?} {prefix:?}"
            );
            assert!(
                (row.height() - 61. * scale).abs() <= 1.5,
                "{context}: a row is {} tall, CSS {}",
                row.height(),
                61. * scale
            );
            let surface = cx
                .update_window(fx.handle, |_, win, _| {
                    let header = Rect::of(win.find("theme-picker-header").bounds());
                    layout::collect(
                        win,
                        "theme picker header",
                        &["theme-picker-header"],
                        header,
                        Axis::Y,
                        |id| {
                            matches!(id, "theme-picker-prefix" | "theme-picker-input")
                                .then_some(Role::Item)
                        },
                    )
                })
                .unwrap();
            layout::assert_clean(&surface, &context);
            keys(cx, &fx, "escape");
        }
    }
}

/// PX6-N5: `.search-container` (`ThemePicker.svelte:251-257`) is 16px
/// padding round the emoji's 27px line (`.search-prefix`, 18px on the
/// page's 1.5) and its divider: 60px, the divider 82.6px under the card's
/// edge at 140%, where GPUI's rounded padding and line came out 2px
/// short. `.current-tag` (`:332-341`) is an inline span: its fill is the
/// 10px face's `normal` line and 2px padding, 16.1px, not the name's
/// 21px line. Rows, swatches and the pill keep the layout invariants.
#[gpui_kit::test]
fn the_theme_picker_header_and_current_pill_have_the_css_heights(cx: &mut TestAppContext) {
    use common::layout::{self, Axis, Rect, Role};
    let fx = fixture(cx);
    for zoom in [100f32, 140., 175.] {
        for (w, h) in [(1600f32, 1000f32), (800., 700.)] {
            open_picker_on(cx, &fx, "nord", zoom);
            gpui_kit::VisualTestContext::from_window(fx.handle, cx)
                .simulate_resize(size(px(w), px(h)));
            settle(cx, &fx);
            let z = zoom / 100.;
            let ctx = format!("{w}x{h} at {zoom}%");
            let (card, header, pill, row) = cx
                .update_window(fx.handle, |_, win, _| {
                    let pill = layout::observed(win, "theme-picker")
                        .into_iter()
                        .find(|o| o.id().starts_with("theme-current-"))
                        .map(|o| o.rect);
                    (
                        Rect::of(win.find("theme-picker").bounds()),
                        Rect::of(win.find("theme-picker-header").bounds()),
                        pill,
                        Rect::of(win.find("theme-option-selected").bounds()),
                    )
                })
                .unwrap();
            let pill = pill.unwrap_or_else(|| panic!("{ctx}: the CURRENT pill"));
            assert!(
                (header.y1 - (card.y0 + 1.) - (59. * z + 1.)).abs() <= 0.75,
                "{ctx}: header {header:?} in card {card:?}, want {}",
                59. * z + 1.
            );
            let want = (10. * 1.2109375 + 4.) * z;
            assert!(
                (pill.height() - want).abs() <= 1.0,
                "{ctx}: pill {pill:?}, want {want} tall"
            );
            assert!(
                pill.y0 >= row.y0 && pill.y1 <= row.y1,
                "{ctx}: inside its row"
            );
            let surface = cx
                .update_window(fx.handle, |_, win, _| {
                    let list = Rect::of(win.find("theme-picker-list").bounds());
                    layout::collect(
                        win,
                        "theme list",
                        &["theme-picker-list"],
                        list,
                        Axis::Y,
                        |id| {
                            if id.starts_with("theme-option") {
                                Some(Role::Item)
                            } else if id.starts_with("theme-current-")
                                || id.starts_with("theme-swatch-")
                            {
                                Some(Role::Part)
                            } else {
                                None
                            }
                        },
                    )
                })
                .unwrap();
            assert!(surface.nodes.len() > 3, "{ctx}: rows observed");
            layout::assert_clean(&surface, &ctx);
            keys(cx, &fx, "escape");
        }
    }
}

/// Opens the picker on `theme` (saved first) at `zoom` in a 1600x1000
/// window, the parity run's.
fn open_picker_on(cx: &mut TestAppContext, fx: &Fixture, theme: &str, zoom: f32) {
    cx.update(|cx| {
        AppState::update_settings(cx, |s| {
            s.theme = theme.into();
            s.zoom_level = zoom as f64;
        })
    });
    gpui_kit::VisualTestContext::from_window(fx.handle, cx)
        .simulate_resize(size(px(1600.), px(1000.)));
    settle(cx, fx);
    open_picker(cx, fx);
    settle(cx, fx);
}

/// The bounds of each row the picker built, by index.
fn picker_rows(cx: &mut TestAppContext, fx: &Fixture) -> Vec<(usize, common::layout::Rect)> {
    let n = fx
        .ws
        .read_with(cx, |ws, cx| {
            ws.theme_picker().map(|p| p.read(cx).names().len())
        })
        .unwrap_or(0);
    let selected = fx.ws.read_with(cx, |ws, cx| {
        ws.theme_picker().and_then(|p| {
            let p = p.read(cx);
            let id = p.selected_id()?;
            let names = p.names();
            let themes = AppState::get(cx).themes.clone();
            names
                .iter()
                .position(|n| themes.themes().iter().any(|t| &t.name == n && t.id == id))
        })
    });
    cx.update_window(fx.handle, |_, w, _| {
        (0..n)
            .filter_map(|i| {
                let id = if Some(i) == selected {
                    gpui_kit::ElementId::Name("theme-option-selected".into())
                } else {
                    gpui_kit::ElementId::NamedInteger("theme-option".into(), i as u64)
                };
                w.find_all(id)
                    .first()
                    .map(|b| (i, common::layout::Rect::of(b.bounds())))
            })
            .collect()
    })
    .unwrap()
}

/// `PX3-N4`: `.theme-item` is 10px + a 21px name line (14px at the page's
/// 1.5) + 2px + an 18px description line + 10px: 61px, which WebKit steps
/// at 85.4px at 140% (the parity run's swatch centres 85.5 apart). GPUI
/// rounded each length and stepped 86. Opening on a theme below the fold
/// reveals it as `scrollIntoView({ block: "nearest" })` does: its bottom
/// on the list's bottom edge (the WebView's selected row y769-854).
#[gpui_kit::test]
fn theme_picker_rows_step_the_css_pitch_and_open_on_the_nearest_edge(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for zoom in [100f32, 140.] {
        open_picker_on(cx, &fx, "gruvbox", zoom);
        let scale = zoom / 100.;
        let rows = picker_rows(cx, &fx);
        assert!(rows.len() >= 6, "{zoom}%: rows built: {rows:?}");
        let (i0, first) = rows[0];
        for &(i, r) in &rows[1..] {
            let want = (i - i0) as f32 * 61. * scale;
            assert!(
                ((r.y0 - first.y0) - want).abs() <= 1.,
                "{zoom}%: row {i} starts {} below row {i0}, CSS {want}",
                r.y0 - first.y0
            );
        }
        let (list, row) = cx
            .update_window(fx.handle, |_, w, _| {
                (
                    common::layout::Rect::of(w.find("theme-picker-list").bounds()),
                    common::layout::Rect::of(w.find("theme-option-selected").bounds()),
                )
            })
            .unwrap();
        assert!(
            (row.y1 - list.y1).abs() <= 1.,
            "{zoom}%: the selected row ends on the list's bottom: {row:?} in {list:?}"
        );
        keys(cx, &fx, "escape");
    }
}

/// `PX3-N3`: `.swatch { border: 1px solid }` in the theme's `--divider`
/// over its accent background (`ThemePicker.svelte:212`, CSS
/// `background-clip: border-box`): the ring is the divider token itself,
/// translucent over the swatch's own fill (the WebView's Desert edge
/// #80c3f3 on its #83c8f9 fill), not the divider flattened onto the
/// window's background (GPUI's #404141).
#[gpui_kit::test]
fn each_swatch_ring_is_its_themes_divider_over_its_accent(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_picker_on(cx, &fx, "dark", 100.);
    let ids: Vec<String> = fx.ws.read_with(cx, |ws, cx| {
        let p = ws.theme_picker().unwrap();
        let names = p.read(cx).names();
        let themes = AppState::get(cx).themes.clone();
        names
            .iter()
            .filter_map(|n| {
                themes
                    .themes()
                    .iter()
                    .find(|t| &t.name == n)
                    .map(|t| t.id.clone())
            })
            .collect()
    });
    let mut checked = 0;
    for (i, id) in ids.iter().enumerate() {
        let swatch = cx
            .update_window(fx.handle, |_, w, _| {
                w.find_all(gpui_kit::ElementId::NamedInteger(
                    "theme-swatch".into(),
                    i as u64,
                ))
                .first()
                .map(|b| b.bounds())
            })
            .unwrap();
        let list = cx
            .update_window(fx.handle, |_, w, _| w.find("theme-picker-list").bounds())
            .unwrap();
        // Built rows include the overscan, outside the list's clip.
        let Some(swatch) = swatch.filter(|b| b.top() >= list.top() && b.bottom() <= list.bottom())
        else {
            continue;
        };
        let t = cx.read(|cx| {
            let themes = AppState::get(cx).themes.clone();
            themes.tokens(&themes.resolve(id, false).id, false)
        });
        let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
        let centre = f32::from(swatch.center().x);
        let ring = common::paint::top_paint(
            &quads,
            scale,
            gpui_kit::point(centre, f32::from(swatch.top()) + 0.5),
        );
        let fill = common::paint::top_paint(
            &quads,
            scale,
            gpui_kit::point(centre, f32::from(swatch.center().y)),
        );
        assert_eq!(
            ring,
            Some(common::paint::Paint::Solid(explorer_gpui::ui::theme::hsla(
                t.divider
            ))),
            "{id}: the ring is the divider token"
        );
        assert_eq!(
            fill,
            Some(common::paint::Paint::Solid(explorer_gpui::ui::theme::hsla(
                t.accent
            ))),
            "{id}: the fill is the accent"
        );
        checked += 1;
    }
    assert!(checked >= 5, "swatches checked: {checked}");
}

/// `PX3-N5`: the overflowing theme list draws the theme's scrollbar thumb
/// and reserves its 8px gutter (11px at 140%, the WebView's selected row
/// ending x1196 where GPUI's ended x1207): rows end 8px of list padding
/// plus the gutter short of the list's right edge.
#[gpui_kit::test]
fn the_theme_list_reserves_the_scrollbar_gutter(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for zoom in [100f32, 140.] {
        open_picker_on(cx, &fx, "gruvbox", zoom);
        settle(cx, &fx);
        let scale = zoom / 100.;
        let (list, row, bar) = cx
            .update_window(fx.handle, |_, w, _| {
                (
                    common::layout::Rect::of(w.find("theme-picker-list").bounds()),
                    common::layout::Rect::of(w.find("theme-option-selected").bounds()),
                    w.find_all("theme-picker-vbar").first().map(|b| b.bounds()),
                )
            })
            .unwrap();
        assert!(bar.is_some(), "{zoom}%: the list draws its scrollbar");
        let want = (8. + 8.) * scale;
        assert!(
            ((list.x1 - row.x1) - want).abs() <= 1.5,
            "{zoom}%: the row stops 8px + the 8px gutter inside: {row:?} in {list:?}"
        );
        keys(cx, &fx, "escape");
    }
}

/// `PX3-N4` windowing: a catalogue of 300 themes builds only the rows the
/// 400px list shows and the overscan, opened at the end and scrolled by
/// the wheel to the middle, and the rows it builds cover the view. A frame
/// costs the view, not the catalogue.
#[gpui_kit::test]
fn a_long_theme_list_builds_only_the_rows_in_view(cx: &mut TestAppContext) {
    let css: Vec<(String, String)> = (0..300)
        .map(|i| {
            (
                format!("t{i:03}.css"),
                format!(
                    "[data-theme=\"t{i:03}\"] {{ color-scheme: dark; --theme-name: \"T {i:03}\"; --theme-description: \"Theme {i}\"; --accent: #ff8800; }}"
                ),
            )
        })
        .collect();
    let refs: Vec<(&str, &str)> = css.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let fx = fixture_with(cx, &refs);
    for zoom in [100f32, 140.] {
        open_picker_on(cx, &fx, "t299", zoom);
        let n = fx.ws.read_with(cx, |ws, cx| {
            ws.theme_picker().unwrap().read(cx).names().len()
        });
        assert!(n >= 300, "{zoom}%: {n} themes listed");
        // 400px over 61px rows: at most 8 meet the view, plus 3 a side.
        let bound = 400 / 61 + 2 + 2 * 3;
        let check = |cx: &mut TestAppContext, what: &str| {
            let rows = picker_rows(cx, &fx);
            assert!(
                rows.len() <= bound,
                "{zoom}%, {what}: {} rows built of {n}",
                rows.len()
            );
            let list = cx
                .update_window(fx.handle, |_, w, _| {
                    common::layout::Rect::of(w.find("theme-picker-list").bounds())
                })
                .unwrap();
            for y in [list.y0 + 1., (list.y0 + list.y1) / 2., list.y1 - 1.] {
                assert!(
                    rows.iter().any(|(_, r)| r.y0 <= y && r.y1 > y),
                    "{zoom}%, {what}: a row covers y{y}: {rows:?}"
                );
            }
        };
        check(cx, "opened at the end");
        // What a frame costs here, for the report (debug build).
        let started = std::time::Instant::now();
        for _ in 0..10 {
            cx.update_window(fx.handle, |_, w, _| w.refresh()).unwrap();
            cx.run_until_parked();
        }
        eprintln!(
            "{zoom}%: {n} themes, {:.2} ms a frame",
            started.elapsed().as_secs_f64() * 100.
        );
        let centre = cx
            .update_window(fx.handle, |_, w, _| {
                w.find("theme-picker-list").bounds().center()
            })
            .unwrap();
        gpui_kit::VisualTestContext::from_window(fx.handle, cx).simulate_event(
            gpui_kit::ScrollEvent {
                position: centre,
                delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(9000.))),
                ..Default::default()
            },
        );
        settle(cx, &fx);
        check(cx, "wheeled up");
        keys(cx, &fx, "escape");
    }
}

/// Batch FRAC review: a theme row is as tall as its content
/// (`ThemePicker.svelte:285-315`): 10px padding round the 21px name, the
/// 2px gap and the description's 18px lines. A theme without a
/// description is 43px (the empty span takes no line); one whose
/// description wraps grows a line, 79px for two. The fixed 61px row cut
/// the second line off under the next row.
#[gpui_kit::test]
fn theme_rows_are_as_tall_as_their_description(cx: &mut TestAppContext) {
    let css = |id: &str, name: &str, desc: Option<&str>| {
        format!(
            "[data-theme=\"{id}\"] {{ color-scheme: dark; --theme-name: \"{name}\";{} --accent: #ff8800; }}",
            desc.map(|d| format!(" --theme-description: \"{d}\";")).unwrap_or_default()
        )
    };
    let themes = [
        ("zqx-a.css".to_string(), css("zqx-a", "Zqx A", None)),
        (
            "zqx-b.css".to_string(),
            css("zqx-b", "Zqx B", Some("One line.")),
        ),
        (
            "zqx-c.css".to_string(),
            css(
                "zqx-c",
                "Zqx C",
                Some(
                    "A long description that wraps onto a second line in the picker, as the \
                     WebView's theme rows grow to fit their text.",
                ),
            ),
        ),
    ];
    let refs: Vec<(&str, &str)> = themes
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let fx = fixture_with(cx, &refs);
    for zoom in [100f32, 140.] {
        open_picker_on(cx, &fx, "zqx-a", zoom);
        cx.simulate_input(fx.handle, "zqx");
        settle(cx, &fx);
        let names = fx
            .ws
            .read_with(cx, |ws, cx| ws.theme_picker().unwrap().read(cx).names());
        assert_eq!(names, ["Zqx A", "Zqx B", "Zqx C"], "{zoom}%");
        let rows = picker_rows(cx, &fx);
        let z = zoom / 100.;
        let mut top = rows[0].1.y0;
        for (k, want) in [43f32, 61., 79.].into_iter().enumerate() {
            let r = rows[k].1;
            assert!(
                (r.y1 - r.y0 - want * z).abs() <= 0.6 && (r.y0 - top).abs() <= 0.6,
                "{zoom}%: {} spans {}..{}, CSS {top}..{}",
                names[k],
                r.y0,
                r.y1,
                top + want * z
            );
            top += want * z;
        }
        keys(cx, &fx, "escape");
    }
}

/// Batch TEXT: a row's height counts the lines its description draws.
/// The description is `<li>` text, so it takes the body's letter spacing
/// at its unrounded 12px; measured at the rounded size without the
/// spacing, a description that fits one drawn line got a two-line row
/// (or the reverse). Descriptions step one glyph at a time across the
/// wrap point at both zooms.
#[gpui_kit::test]
fn a_theme_rows_height_counts_the_lines_its_description_draws(cx: &mut TestAppContext) {
    let lengths: Vec<usize> = (58..=78).collect();
    let themes: Vec<(String, String)> = lengths
        .iter()
        .map(|&n| {
            let desc = format!("{} zz", "x".repeat(n));
            (
                format!("zqx-{n}.css"),
                format!(
                    "[data-theme=\"zqx-{n}\"] {{ color-scheme: dark; --theme-name: \"Zqx {n}\"; --theme-description: \"{desc}\"; --accent: #ff8800; }}"
                ),
            )
        })
        .collect();
    let refs: Vec<(&str, &str)> = themes
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let fx = fixture_with(cx, &refs);
    let mut wraps = std::collections::BTreeSet::new();
    for zoom in [100f32, 140.] {
        let z = zoom / 100.;
        open_picker_on(cx, &fx, "zqx-58", zoom);
        cx.simulate_input(fx.handle, "zqx");
        settle(cx, &fx);
        // Every row, scrolled into view a few at a time.
        for k in 0..lengths.len() {
            if k > 0 {
                keys(cx, &fx, "down");
            }
            let names = fx
                .ws
                .read_with(cx, |ws, cx| ws.theme_picker().unwrap().read(cx).names());
            let n: usize = names[k].trim_start_matches("Zqx ").parse().unwrap();
            let desc = format!("{} zz", "x".repeat(n));
            let row = picker_rows(cx, &fx)
                .into_iter()
                .find(|(i, _)| *i == k)
                .map(|(_, r)| r)
                .unwrap_or_else(|| panic!("{zoom}%: row {k} built"));
            let drawn = cx
                .update_window(fx.handle, |_, w, _| {
                    gpui_kit::base::test_support::texts(w)
                        .into_iter()
                        .find(|t| t.text() == desc.as_str())
                        .map(|t| t.bounds())
                })
                .unwrap()
                .unwrap_or_else(|| {
                    let all = cx
                        .update_window(fx.handle, |_, w, _| {
                            gpui_kit::base::test_support::texts(w)
                                .into_iter()
                                .filter(|t| t.text().contains("xx") || t.text().contains("Zqx"))
                                .map(|t| (t.text().to_string(), t.bounds()))
                                .collect::<Vec<_>>()
                        })
                        .unwrap();
                    panic!("{zoom}%: description {n} drawn: {all:?} names {names:?}")
                });
            let lines = (f32::from(drawn.size.height) / (18. * z)).round();
            wraps.insert((zoom as u32, lines as u32));
            let want = (43. + 18. * lines) * z;
            assert!(
                (row.y1 - row.y0 - want).abs() <= 0.6,
                "{zoom}%: {n} x's draw {lines} lines ({drawn:?}) in a row {}px tall, CSS {want}",
                row.y1 - row.y0
            );
        }
        keys(cx, &fx, "escape");
    }
    // The sweep crossed the wrap point at both zooms.
    for zoom in [100, 140] {
        assert!(
            wraps.contains(&(zoom, 1)) && wraps.contains(&(zoom, 2)),
            "{zoom}%: one and two lines both drawn: {wraps:?}"
        );
    }
}

fn pointer_to(cx: &mut TestAppContext, fx: &Fixture, x: f32, y: f32) {
    gpui_kit::VisualTestContext::from_window(fx.handle, cx).simulate_mouse_move(
        gpui_kit::point(px(x), px(y)),
        None,
        gpui_kit::Modifiers::none(),
    );
    settle(cx, fx);
}

/// The theme id of visible picker row `i`.
fn row_theme(cx: &mut TestAppContext, fx: &Fixture, i: usize) -> String {
    fx.ws.read_with(cx, |ws, cx| {
        let name = ws.theme_picker().unwrap().read(cx).names()[i].clone();
        AppState::get(cx)
            .themes
            .themes()
            .iter()
            .find(|t| t.name == name)
            .unwrap()
            .id
            .clone()
    })
}

/// FRAC-R5 (`ThemePicker.svelte:203`, `mouseMoved` `:41`, `:167`): once the
/// pointer has moved, entering a row selects it and so previews it live;
/// the pointer resting where the picker opened, or a row the keyboard
/// moved under it, does not; Escape still restores the saved theme.
#[gpui_kit::test]
fn hovering_a_theme_row_selects_and_previews_it_after_the_mouse_moves(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_picker_on(cx, &fx, "dark", 100.);
    let saved_accent = accent(cx);
    let start = selected(cx, &fx);
    let rows = picker_rows(cx, &fx);
    let sel = rows
        .iter()
        .position(|(i, _)| row_theme(cx, &fx, *i) == start.clone().unwrap())
        .expect("the current theme's row is built");
    // Two rows that are not the selection, apart.
    let others: Vec<(usize, common::layout::Rect)> = rows
        .iter()
        .copied()
        .filter(|(i, _)| *i != rows[sel].0)
        .collect();
    let (a, ra) = others[0];
    let (b, rb) = others[1];
    let mid = |r: common::layout::Rect, dx: f32| ((r.x0 + 40. + dx), (r.y0 + r.y1) / 2.);
    // The first move only brings the pointer over row a: nothing changes.
    let (x, y) = mid(ra, 0.);
    pointer_to(cx, &fx, x, y);
    assert_eq!(
        selected(cx, &fx),
        start,
        "the pointer arriving selects nothing"
    );
    assert_eq!(accent(cx), saved_accent);
    // Moving on inside row a enters nothing new; entering row b selects it
    // and previews its theme.
    let (x, y) = mid(ra, 20.);
    pointer_to(cx, &fx, x, y);
    assert_eq!(selected(cx, &fx), start);
    let (x, y) = mid(rb, 20.);
    pointer_to(cx, &fx, x, y);
    let b_id = row_theme(cx, &fx, b);
    assert_eq!(selected(cx, &fx).as_deref(), Some(b_id.as_str()));
    let b_accent = cx.read(|cx| {
        let themes = AppState::get(cx).themes.clone();
        themes.tokens(&b_id, false).accent
    });
    assert_eq!(accent(cx), b_accent, "row b previews");
    // The keyboard moves the selection; the row under the pointer does
    // not take it back until the pointer moves into another row.
    keys(cx, &fx, "down");
    let after_key = selected(cx, &fx);
    assert_ne!(after_key.as_deref(), Some(b_id.as_str()));
    let (x, y) = mid(rb, 22.);
    pointer_to(cx, &fx, x, y);
    assert_eq!(selected(cx, &fx), after_key, "still over row b");
    let (x, y) = mid(ra, 22.);
    pointer_to(cx, &fx, x, y);
    let a_id = row_theme(cx, &fx, a);
    assert_eq!(selected(cx, &fx).as_deref(), Some(a_id.as_str()));
    // Escape: the saved theme draws again and stays saved.
    keys(cx, &fx, "escape");
    assert!(!picker_open(cx, &fx));
    assert_eq!(accent(cx), saved_accent);
    assert_ne!(saved_theme(&fx).as_deref(), Some(a_id.as_str()));
}

/// ST-R3: `hacker.css` sets `--font-family` to a monospace stack, so the
/// shell draws its UI in monospace there and in Inter on every other theme.
#[gpui_kit::test]
fn the_hacker_theme_draws_the_ui_in_monospace_and_others_in_inter(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let family = |cx: &mut TestAppContext| {
        cx.read(|cx| explorer_gpui::ui::theme::ui_font_family(cx).to_string())
    };
    assert_eq!(family(cx), explorer_gpui::ui::theme::UI_FONT);
    open_picker(cx, &fx);
    type_text(cx, &fx, "hacker");
    keys(cx, &fx, "enter");
    assert_eq!(saved_theme(&fx).as_deref(), Some("hacker"));
    let hacker = family(cx);
    assert_ne!(hacker, explorer_gpui::ui::theme::UI_FONT, "hacker is mono");
    assert_eq!(
        cx.read(|cx| gpui_kit::component::Theme::global(cx)
            .font_family
            .to_string()),
        hacker,
        "the shared widgets take it too"
    );
    open_picker(cx, &fx);
    type_text(cx, &fx, "aurora");
    keys(cx, &fx, "enter");
    assert_eq!(family(cx), explorer_gpui::ui::theme::UI_FONT);
}

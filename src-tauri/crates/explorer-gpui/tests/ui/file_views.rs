//! Headless UI tests for the Details, List and Tiles residuals (backlog
//! batch DV): List's column flow (`list-column-flow.spec`: windowing, the
//! wheel, keys, a short pane), layout stability under long names and
//! rename (`list-layout-stable`, `tiles-rename-no-shift`), rename ownership
//! and lifetime (`rename-per-pane`, `inline-mutation-lifetime`), and the
//! empty-folder cue after a move (`empty-folder-move`, #678).

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::settings::Settings;
use explorer_gpui::domain::thumbnails::ThumbnailSize;
use explorer_gpui::model::config_watch::ManualConfigWatcher;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::pane::PaneView;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, InputEvent as _, Modifiers,
    Pixels, Point, ScrollDelta, SharedString, TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    _config_dir: TempDir,
    root: PathBuf,
    /// The private config folder (`settings.json`, `folder-views.json`).
    config: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    watcher: ManualWatcher,
    config_watch: ManualConfigWatcher,
}

fn s(p: &Path) -> String {
    common::wire(p)
}

/// `count` files `file-0000.md`.. in a fresh folder, in a `w`×`h` window.
fn fixture(
    cx: &mut TestAppContext,
    count: usize,
    (w, h): (f32, f32),
    settings: impl FnOnce(&mut Settings),
) -> Fixture {
    fixture_with(
        cx,
        |root| {
            for i in 0..count {
                fs::write(root.join(format!("file-{i:04}.md")), "x").unwrap();
            }
        },
        (w, h),
        settings,
    )
}

fn fixture_with(
    cx: &mut TestAppContext,
    files: impl FnOnce(&Path),
    (w, h): (f32, f32),
    settings: impl FnOnce(&mut Settings),
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    files(&root);
    let start = s(&root);
    let watcher = ManualWatcher::default();
    let config_dir = tempfile::tempdir().unwrap();
    let config = explorer_gpui::domain::wire::canonicalize(config_dir.path()).unwrap();
    let config_watch = ManualConfigWatcher::default();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(Some(config.join("gpui-state.json")));
        state.settings.new_tab_home = false;
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
        state.config_watcher = Rc::new(config_watch.clone());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        settings(&mut state.settings);
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(w), px(h)),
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
    // The window has the user's focus: a press elsewhere blurs (and so
    // commits) an open rename box only in an active window.
    cx.update_window(handle, |_, w, _| w.activate_window())
        .unwrap();
    let fx = Fixture {
        _dir: dir,
        _config_dir: config_dir,
        root,
        config,
        handle,
        ws,
        watcher,
        config_watch,
    };
    settle(cx, &fx);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn with_window<R>(
    cx: &mut TestAppContext,
    fx: &Fixture,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    cx.update_window(fx.handle, |_, w, cx| f(w, cx)).unwrap()
}

/// One raw key press (`down`, `held` for an auto-repeat) or release, as
/// the platform sends them; `keys` only presses.
fn key_event(cx: &mut TestAppContext, fx: &Fixture, down: bool, key: &'static str, held: bool) {
    let keystroke = gpui_kit::Keystroke::parse(key).unwrap();
    with_window(cx, fx, move |w, cx| {
        let event = if down {
            gpui_kit::PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
                keystroke,
                is_held: held,
                prefer_character_input: false,
            })
        } else {
            gpui_kit::PlatformInput::KeyUp(gpui_kit::KeyUpEvent { keystroke })
        };
        w.dispatch_event(event, cx);
    });
    settle(cx, fx);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

/// Presses `key` (Tab or Shift+Tab) until `there` holds: the sidebar's
/// headers and locations sit before the pane in the window's order.
fn tab_until(
    cx: &mut TestAppContext,
    fx: &Fixture,
    key: &str,
    there: impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) -> bool,
) -> bool {
    for _ in 0..40 {
        keys(cx, fx, key);
        if with_window(cx, fx, &there) {
            return true;
        }
    }
    false
}

fn type_text(cx: &mut TestAppContext, fx: &Fixture, text: &str) {
    with_window(cx, fx, |w, cx| w.input(text, cx));
    settle(cx, fx);
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run::keys(id));
    settle(cx, fx);
}

fn find(
    cx: &mut TestAppContext,
    fx: &Fixture,
    id: impl Into<SharedString>,
) -> Option<Bounds<Pixels>> {
    let id = id.into();
    with_window(cx, fx, move |w, _| w.try_find(id).map(|e| e.bounds()))
}

fn entry_id(fx: &Fixture, name: &str) -> SharedString {
    SharedString::from(format!("entry-{}", s(&fx.root.join(name))))
}

fn entry(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> Option<Bounds<Pixels>> {
    let id = entry_id(fx, name);
    find(cx, fx, id)
}

fn pane(cx: &mut TestAppContext, fx: &Fixture) -> Entity<PaneView> {
    fx.ws.read_with(cx, |ws, _| ws.active_pane())
}

fn name(i: usize) -> String {
    format!("file-{i:04}.md")
}

/// The cursor's position in the listing.
fn cursor(cx: &mut TestAppContext, fx: &Fixture) -> Option<usize> {
    let p = pane(cx, fx);
    p.read_with(cx, |p, _| p.state.cursor())
}

fn selected_count(cx: &mut TestAppContext, fx: &Fixture) -> usize {
    let p = pane(cx, fx);
    p.read_with(cx, |p, _| p.state.selected_entries().len())
}

fn list_box(cx: &mut TestAppContext, fx: &Fixture) -> Bounds<Pixels> {
    let id = pane(cx, fx).read_with(cx, |p, _| p.id);
    find(cx, fx, format!("pane-{id}")).expect("the list")
}

/// How far the column flow is scrolled sideways, in window pixels.
fn flow_offset(cx: &mut TestAppContext, fx: &Fixture) -> f32 {
    let flow = find(cx, fx, "list-flow").expect("the flow");
    let canvas = find(cx, fx, "list-canvas").expect("its canvas");
    f32::from(flow.left() - canvas.left())
}

fn wheel(
    cx: &mut TestAppContext,
    fx: &Fixture,
    at: Point<Pixels>,
    delta: ScrollDelta,
    modifiers: Modifiers,
) {
    with_window(cx, fx, |w, cx| {
        w.dispatch_event(
            gpui_kit::ScrollEvent {
                position: at,
                delta,
                modifiers,
                touch_phase: gpui_kit::TouchPhase::Moved,
                source: Default::default(),
            }
            .to_platform_input(),
            cx,
        );
    });
    settle(cx, fx);
}

/// A DOM-style wheel (positive down/right) in pixels.
fn wheel_px(cx: &mut TestAppContext, fx: &Fixture, dx: f32, dy: f32) {
    let at = list_box(cx, fx).center();
    wheel(
        cx,
        fx,
        at,
        ScrollDelta::Pixels(point(px(-dx), px(-dy))),
        Modifiers::default(),
    );
}

/// Rows per List column, from where entry 1 sits against entry 0.
fn flow_rows(cx: &mut TestAppContext, fx: &Fixture) -> usize {
    let first = entry(cx, fx, &name(0)).unwrap();
    (1..200)
        .find(|&i| entry(cx, fx, &name(i)).is_some_and(|b| b.left() > first.left() + px(5.)))
        .expect("a second column")
}

fn click(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>) {
    with_window(cx, fx, |w, cx| {
        w.dispatch_event(
            gpui_kit::MouseDownEvent {
                button: gpui_kit::MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        w.dispatch_event(
            gpui_kit::MouseUpEvent {
                button: gpui_kit::MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    });
    settle(cx, fx);
}

// ── List's column flow (`list-column-flow.spec`) ───────────────────────────

/// Entries flow column-major (entry i at column i / R, row i % R, 276px
/// columns of 30px slots), and only the columns in view (plus a margin)
/// are drawn, at the start, the middle and the end of a 2,000-entry folder.
#[gpui_kit::test]
fn the_flow_places_entries_column_major_and_draws_only_a_window(cx: &mut TestAppContext) {
    let count = 2000;
    let fx = fixture(cx, count, (1100., 700.), |_| {});
    run(cx, &fx, CommandId::ViewList);
    let r = flow_rows(cx, &fx);
    assert!(r > 4, "the pane holds more than the floor: {r}");
    let origin = entry(cx, &fx, &name(0)).unwrap();
    for i in [1, r - 1, r, 2 * r + 3] {
        let b = entry(cx, &fx, &name(i)).unwrap_or_else(|| panic!("{i} drawn"));
        let (col, row) = ((i / r) as f32, (i % r) as f32);
        assert!(
            (f32::from(b.left() - origin.left()) - col * 276.).abs() < 0.5
                && (f32::from(b.top() - origin.top()) - row * 30.).abs() < 0.5,
            "{i}: {b:?} from {origin:?}"
        );
    }
    let width = f32::from(list_box(cx, &fx).size.width);
    let bound = ((width / 276.).ceil() as usize + 5) * r;
    let drawn = |cx: &mut TestAppContext| {
        let ids: Vec<SharedString> = (0..count).map(|i| entry_id(&fx, &name(i))).collect();
        with_window(cx, &fx, move |w, _| {
            ids.into_iter()
                .enumerate()
                .filter(|(_, id)| w.try_find(id.clone()).is_some())
                .map(|(i, _)| i)
                .collect::<Vec<_>>()
        })
    };
    let at_start = drawn(cx);
    assert!(at_start.len() <= bound, "{} drawn", at_start.len());
    assert_eq!(at_start.first(), Some(&0));
    // To the middle: the wheel scrolls sideways.
    let target = (count / 2 / r) as f32 * 276.;
    wheel_px(cx, &fx, 0., target);
    assert_eq!(flow_offset(cx, &fx), target);
    let middle = drawn(cx);
    assert!(middle.len() <= bound, "{} drawn", middle.len());
    assert!(
        middle[0] > 0 && middle.contains(&(count / 2)),
        "the window follows the offset: {}..{}",
        middle[0],
        middle[middle.len() - 1]
    );
    // And the end.
    wheel_px(cx, &fx, 0., 1_000_000.);
    let end = drawn(cx);
    assert!(end.len() <= bound);
    assert_eq!(end.last(), Some(&(count - 1)));
    let last = entry(cx, &fx, &name(count - 1)).unwrap();
    assert!(
        last.right() <= list_box(cx, &fx).right(),
        "the last column in view"
    );
}

/// `listWheelStep`: a vertical wheel scrolls the flow sideways once (not
/// twice: the flow's own scroller would add it again), a line is a 30px
/// slot, a horizontal-dominant gesture scrolls natively by its own
/// horizontal delta, Ctrl-wheel leaves the flow alone, and no wheel
/// scrolls it vertically.
#[gpui_kit::test]
fn the_wheel_scrolls_the_flow_sideways_once(cx: &mut TestAppContext) {
    let fx = fixture(cx, 2000, (1100., 700.), |_| {});
    run(cx, &fx, CommandId::ViewList);
    let top = entry(cx, &fx, &name(0)).unwrap().top();
    let at = list_box(cx, &fx).center();
    let step = |cx: &mut TestAppContext, delta: ScrollDelta, mods: Modifiers| {
        let before = flow_offset(cx, &fx);
        wheel(cx, &fx, at, delta, mods);
        flow_offset(cx, &fx) - before
    };
    let none = Modifiers::default();
    let pixels = |dx: f32, dy: f32| ScrollDelta::Pixels(point(px(-dx), px(-dy)));
    assert_eq!(step(cx, pixels(0., 1000.), none), 1000.);
    assert_eq!(step(cx, pixels(0., 100.), none), 100.);
    assert_eq!(step(cx, pixels(0., -90.), none), -90.);
    assert_eq!(step(cx, pixels(10., -90.), none), -90., "vertical-dominant");
    assert_eq!(step(cx, pixels(80., 20.), none), 80., "native sideways");
    assert_eq!(
        step(cx, ScrollDelta::Lines(point(0., -2.)), none),
        60.,
        "a line is one slot"
    );
    let ctrl = Modifiers {
        control: true,
        ..Default::default()
    };
    assert_eq!(step(cx, pixels(0., 100.), ctrl), 0., "Ctrl-wheel is zoom's");
    // Rows never moved vertically.
    wheel_px(cx, &fx, 0., -1_000_000.);
    assert_eq!(flow_offset(cx, &fx), 0.);
    assert_eq!(entry(cx, &fx, &name(0)).unwrap().top(), top);
}

/// Arrows, column boundaries, pages, Home/End and modifiers move the cursor
/// through the flow and reveal it ("arrows, boundaries, pages, Home/End and
/// modifiers reveal and focus actual entries").
#[gpui_kit::test]
fn keys_walk_the_flow_and_reveal_the_cursor(cx: &mut TestAppContext) {
    let fx = fixture(cx, 100, (1100., 700.), |_| {});
    run(cx, &fx, CommandId::ViewList);
    let r = flow_rows(cx, &fx);
    let first = entry(cx, &fx, &name(0)).unwrap();
    click(cx, &fx, first.center());
    assert_eq!(cursor(cx, &fx), Some(0));
    for (key, want) in [
        ("up", 0),
        ("down", 1),
        ("right", r + 1),
        ("left", 1),
        ("end", 99),
        ("right", 99),
        ("down", 99),
        ("home", 0),
    ] {
        keys(cx, &fx, key);
        assert_eq!(cursor(cx, &fx), Some(want), "{key}");
    }
    keys(cx, &fx, "shift-down");
    keys(cx, &fx, "shift-down");
    assert_eq!(selected_count(cx, &fx), 3);
    keys(cx, &fx, "ctrl-down");
    assert_eq!(cursor(cx, &fx), Some(3));
    assert_eq!(selected_count(cx, &fx), 3, "Ctrl moves the cursor only");
    let width = f32::from(list_box(cx, &fx).size.width) - 16.;
    let page = (((width + 16.) / 276.).floor() as usize).max(1);
    keys(cx, &fx, "pagedown");
    assert_eq!(cursor(cx, &fx), Some(page * r + 3));
    keys(cx, &fx, "pageup");
    assert_eq!(cursor(cx, &fx), Some(3));
    keys(cx, &fx, "ctrl-end");
    assert_eq!(cursor(cx, &fx), Some(99));
    assert!(flow_offset(cx, &fx) > 0.);
    let last = entry(cx, &fx, &name(99)).expect("revealed");
    assert!(last.right() <= list_box(cx, &fx).right());
    keys(cx, &fx, "ctrl-home");
    assert_eq!(cursor(cx, &fx), Some(0));
    assert_eq!(flow_offset(cx, &fx), 0.);
}

/// "typeahead and Tab reentry reveal a distant unmounted entry" (DV-LCF-1):
/// with the cursor wheeled far out of view and the keyboard elsewhere, Tab
/// back into the list reveals the cursor (`FileList.svelte`'s
/// `handleFocusIn` on the viewport: `scrollToSelected`), while a pointer
/// press that brings the keyboard back leaves the scroll where it was.
#[gpui_kit::test]
fn tab_into_the_list_reveals_the_cursor_and_a_press_does_not(cx: &mut TestAppContext) {
    let fx = fixture(cx, 400, (1100., 700.), |_| {});
    run(cx, &fx, CommandId::ViewList);
    let r = flow_rows(cx, &fx);
    let focused = |cx: &mut TestAppContext| {
        let p = pane(cx, &fx);
        with_window(cx, &fx, |w, cx| p.read(cx).focus_handle_ref().is_focused(w))
    };
    let away = |cx: &mut TestAppContext, leave: &str| {
        keys(cx, &fx, "ctrl-end");
        assert_eq!(cursor(cx, &fx), Some(399));
        if leave == "shift-tab" {
            // Back to the navigation bar's last button.
            keys(cx, &fx, "shift-tab");
        }
        wheel_px(cx, &fx, 0., -1_000_000.);
        assert_eq!(flow_offset(cx, &fx), 0.);
        assert!(entry(cx, &fx, &name(399)).is_none(), "scrolled out of view");
        if leave == "blur" {
            with_window(cx, &fx, |w, cx| w.blur(cx));
            settle(cx, &fx);
        }
        assert!(!focused(cx), "the keyboard is elsewhere");
    };

    away(cx, "shift-tab");
    keys(cx, &fx, "tab");
    assert!(focused(cx), "Tab reaches the list");
    let last = entry(cx, &fx, &name(399)).expect("Tab reveals the cursor");
    assert!(last.right() <= list_box(cx, &fx).right() + px(1.));
    assert!(flow_offset(cx, &fx) > 0.);

    away(cx, "blur");
    let gap = {
        let a = entry(cx, &fx, &name(r)).expect("the second column");
        point(a.left() - px(6.), a.top() + px(4.))
    };
    let button = gpui_kit::MouseButton::Left;
    mouse(
        cx,
        &fx,
        gpui_kit::MouseDownEvent {
            button,
            position: gap,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    assert!(focused(cx), "the press brings the keyboard back");
    assert_eq!(flow_offset(cx, &fx), 0., "a press does not reveal");
    mouse(
        cx,
        &fx,
        gpui_kit::MouseUpEvent {
            button,
            position: gap,
            modifiers: Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input(),
    );
    assert_eq!(flow_offset(cx, &fx), 0.);
}

/// Tab leaves the list for the next stop in the window's order (the
/// navigation bar's buttons, `NavigationBar.svelte`), in List and Tiles
/// too, and leaving does not scroll it. Without the bar, Tab still leaves
/// for the pane's own stop and the sidebar's handle, and coming back does
/// not snap the scroll to the cursor either.
#[gpui_kit::test]
fn tab_leaves_the_list_without_snapping_its_scroll(cx: &mut TestAppContext) {
    for (view, address_bar) in [
        (CommandId::ViewList, true),
        (CommandId::ViewTiles, true),
        (CommandId::ViewList, false),
        (CommandId::ViewTiles, false),
    ] {
        let fx = fixture(cx, 400, (1100., 700.), |s| s.show_address_bar = address_bar);
        run(cx, &fx, view);
        let first = entry(cx, &fx, &name(0)).expect("drawn");
        click(cx, &fx, first.center());
        assert_eq!(cursor(cx, &fx), Some(0));
        wheel_px(cx, &fx, 0., 6000.);
        assert!(
            entry(cx, &fx, &name(0)).is_none(),
            "{view:?}: wheeled away from the cursor"
        );
        let p = pane(cx, &fx);
        let on_list = |cx: &mut TestAppContext| {
            let p = p.clone();
            with_window(cx, &fx, move |w, cx| {
                p.read(cx).focus_handle_ref().is_focused(w)
            })
        };
        for key in ["tab", "shift-tab"] {
            keys(cx, &fx, key);
            assert!(
                !on_list(cx),
                "{view:?} {key} (bar {address_bar}): the keyboard left the list"
            );
            assert!(
                entry(cx, &fx, &name(0)).is_none(),
                "{view:?} {key}: the scroll stayed"
            );
            // Back onto the list for the next key.
            let other = if key == "tab" { "shift-tab" } else { "tab" };
            keys(cx, &fx, other);
            assert!(on_list(cx), "{view:?}: {other} comes back to the list");
            wheel_px(cx, &fx, 0., 6000.);
        }
    }
}

/// RN-3 and RN-4 (`file-list-backward-focus.spec.ts`,
/// `file-list-focus.spec.ts`), in every view: the cursor row is the list's
/// one roving stop. Shift+Tab from it reaches the control before the list
/// (Details: the header's last separator; List and Tiles: the bar's last
/// drawn button), and Tab comes back to it with a Ctrl+click selection and its
/// cursor unchanged; after Ctrl+End, leaving and scrolling to the start,
/// Tab reveals the cursor again; and Enter on the Tab-entered cursor opens
/// it.
#[gpui_kit::test]
fn tab_out_and_back_keeps_the_selection_in_every_view(cx: &mut TestAppContext) {
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        let fx = fixture_with(
            cx,
            |root| {
                fs::create_dir(root.join("a-folder")).unwrap();
                for i in 0..400 {
                    fs::write(root.join(format!("file-{i:04}.md")), "x").unwrap();
                }
            },
            (1100., 700.),
            |_| {},
        );
        with_window(cx, &fx, |w, _| w.activate_window());
        settle(cx, &fx);
        run(cx, &fx, view);
        let p = pane(cx, &fx);
        let on_list = |cx: &mut TestAppContext| {
            let p = p.clone();
            with_window(cx, &fx, move |w, cx| {
                p.read(cx).focus_handle_ref().is_focused(w)
            })
        };
        let first = entry(cx, &fx, &name(0)).expect("drawn");
        click(cx, &fx, first.center());
        let third = entry(cx, &fx, &name(2)).expect("drawn");
        with_window(cx, &fx, |w, cx| {
            let ctrl = Modifiers {
                control: true,
                ..Default::default()
            };
            w.dispatch_event(
                gpui_kit::MouseDownEvent {
                    button: gpui_kit::MouseButton::Left,
                    position: third.center(),
                    modifiers: ctrl,
                    click_count: 1,
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            w.dispatch_event(
                gpui_kit::MouseUpEvent {
                    button: gpui_kit::MouseButton::Left,
                    position: third.center(),
                    modifiers: ctrl,
                    click_count: 1,
                }
                .to_platform_input(),
                cx,
            );
        });
        settle(cx, &fx);
        assert_eq!(selected_count(cx, &fx), 2, "{view:?}: the Ctrl+click added");
        let endpoint = cursor(cx, &fx);
        // Enter the list from the keyboard, as `tabIntoFileList` does.
        keys(cx, &fx, "shift-tab");
        keys(cx, &fx, "tab");
        assert!(on_list(cx), "{view:?}: Tab enters the list");
        keys(cx, &fx, "shift-tab");
        assert!(!on_list(cx), "{view:?}: Shift+Tab leaves the list");
        let before = if view == CommandId::ViewDetails {
            (0..8usize).any(|i| {
                with_window(cx, &fx, move |w, _| {
                    w.try_find(("col-sep-ring", i)).is_some()
                })
            })
        } else {
            // The bar's last stop: its last crumb.
            with_window(cx, &fx, |w, _| {
                w.within("nav-bar").try_find("control-ring").is_some()
            })
        };
        assert!(before, "{view:?}: for the control before the list");
        keys(cx, &fx, "tab");
        assert!(on_list(cx), "{view:?}: Tab comes back");
        assert_eq!(selected_count(cx, &fx), 2, "{view:?}: the selection stayed");
        assert_eq!(cursor(cx, &fx), endpoint, "{view:?}: and its cursor");

        // A distant cursor, scrolled out of view while the keyboard was
        // elsewhere, comes back into view with Tab.
        keys(cx, &fx, "ctrl-end");
        let last = cursor(cx, &fx);
        keys(cx, &fx, "shift-tab");
        if view == CommandId::ViewList {
            wheel_px(cx, &fx, 0., -1_000_000.);
        } else {
            wheel_px(cx, &fx, 0., -1_000_000_000.);
        }
        assert!(
            entry(cx, &fx, &name(399)).is_none(),
            "{view:?}: scrolled away"
        );
        keys(cx, &fx, "tab");
        assert!(on_list(cx), "{view:?}: Tab reaches the list");
        assert_eq!(cursor(cx, &fx), last, "{view:?}: at the same cursor");
        let shown = entry(cx, &fx, &name(399)).expect("Tab reveals the cursor");
        let list = list_box(cx, &fx);
        // Along the axis the view scrolls (List's columns run sideways).
        let inside = if view == CommandId::ViewList {
            shown.left() >= list.left() - px(1.) && shown.right() <= list.right() + px(1.)
        } else {
            shown.top() >= list.top() - px(1.) && shown.bottom() <= list.bottom() + px(1.)
        };
        assert!(inside, "{view:?}: inside the list: {shown:?} in {list:?}");

        // Enter on the Tab-entered cursor opens it.
        keys(cx, &fx, "ctrl-home");
        keys(cx, &fx, "shift-tab");
        keys(cx, &fx, "tab");
        keys(cx, &fx, "enter");
        let at = p.read_with(cx, |p, _| p.state.path().to_string());
        assert_eq!(at, s(&fx.root.join("a-folder")), "{view:?}: Enter opens it");
    }
}

/// The navigation bar's buttons are `<button>`s (`NavigationBar.svelte`):
/// Tab reaches them, they draw the `:focus-visible` ring, and Enter and
/// Space press them; a pointer press leaves the keyboard on the list.
/// Enter presses on each press and auto-repeat, Space once on its release
/// (`HTMLButtonElement`), so a held Space never repeats.
#[gpui_kit::test]
fn the_navigation_buttons_take_tab_and_enter_and_a_press_keeps_the_list(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        |root| {
            fs::create_dir_all(root.join("sub/deeper/deepest")).unwrap();
            fs::write(root.join("sub/in.txt"), "x").unwrap();
        },
        (1100., 700.),
        |_| {},
    );
    let p = pane(cx, &fx);
    let at = |cx: &mut TestAppContext| p.read_with(cx, |p, _| p.state.path().to_string());
    let root = s(&fx.root);
    let sub = s(&fx.root.join("sub"));
    let deeper = s(&fx.root.join("sub/deeper"));
    let deepest = s(&fx.root.join("sub/deeper/deepest"));
    p.update(cx, |p, cx| p.navigate(&sub, cx));
    settle(cx, &fx);
    assert_eq!(at(cx), sub);
    let on = |cx: &mut TestAppContext, i: usize| {
        let p = p.clone();
        with_window(cx, &fx, move |w, cx| p.read(cx).nav_focus(i).is_focused(w))
    };
    let on_list = |cx: &mut TestAppContext| {
        let p = p.clone();
        with_window(cx, &fx, move |w, cx| {
            p.read(cx).focus_handle_ref().is_focused(w)
        })
    };

    // Tab from the list wraps round through the sidebar and the pane's own
    // stop to Back, its first button.
    let back = p.read_with(cx, |p, _| p.nav_focus(0).clone());
    assert!(
        tab_until(cx, &fx, "tab", |w, _| back.is_focused(w)),
        "Tab from the list wraps to Back"
    );
    assert!(find(cx, &fx, "control-ring").is_some(), "the keyboard ring");
    // `:focus-visible` holds until a pointer press, not a pointer move.
    with_window(cx, &fx, |w, cx| w.hover("up", cx));
    settle(cx, &fx);
    assert!(
        find(cx, &fx, "control-ring").is_some(),
        "a pointer move keeps the ring"
    );
    keys(cx, &fx, "enter");
    assert_eq!(at(cx), root, "Enter pressed Back");
    assert!(on(cx, 0), "the button keeps the keyboard");
    keys(cx, &fx, "tab");
    assert!(on(cx, 1));
    key_event(cx, &fx, true, "space", false);
    assert_eq!(at(cx), root, "Space's press only arms Forward");
    key_event(cx, &fx, true, "space", true);
    key_event(cx, &fx, true, "space", true);
    assert_eq!(at(cx), root, "a held Space does not repeat");
    key_event(cx, &fx, false, "space", false);
    assert_eq!(at(cx), sub, "Space's release pressed Forward");
    key_event(cx, &fx, false, "space", false);
    assert_eq!(at(cx), sub, "a release with no press does nothing");

    // A held Enter presses again with each repeat, and its release presses
    // nothing: Back twice, not three times.
    for dir in [&deeper, &deepest] {
        p.update(cx, |p, cx| p.navigate(dir, cx));
        settle(cx, &fx);
    }
    keys(cx, &fx, "shift-tab");
    assert!(on(cx, 0));
    key_event(cx, &fx, true, "enter", false);
    assert_eq!(at(cx), deeper);
    key_event(cx, &fx, true, "enter", true);
    assert_eq!(at(cx), sub, "Enter's repeat pressed Back again");
    key_event(cx, &fx, false, "enter", false);
    assert_eq!(at(cx), sub, "Enter's release pressed nothing");
    // Space presses once: Forward one step, not two.
    keys(cx, &fx, "tab");
    assert!(on(cx, 1));
    key_event(cx, &fx, true, "space", false);
    key_event(cx, &fx, false, "space", false);
    assert_eq!(at(cx), deeper, "Space pressed Forward once");
    p.update(cx, |p, cx| p.navigate(&sub, cx));
    settle(cx, &fx);

    // A press runs the button and leaves the keyboard on the list.
    let list = p.read_with(cx, |p, _| p.focus_handle_ref().clone());
    assert!(
        tab_until(cx, &fx, "shift-tab", |w, _| list.is_focused(w)),
        "Shift+Tab wraps back to the list"
    );
    let up = find(cx, &fx, "up").expect("the Up button");
    click(cx, &fx, up.center());
    assert_eq!(at(cx), root, "the press went up");
    assert!(on_list(cx), "the list kept the keyboard");
    assert!(find(cx, &fx, "control-ring").is_none());
}

/// Review round 4: Space armed on a button that then loses focus presses
/// nothing on its release, even with focus back by then (the button left
/// `:active` on the blur; `ButtonKeys::focus`).
#[gpui_kit::test]
fn a_space_armed_on_a_blurred_button_presses_nothing(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        |root| fs::create_dir_all(root.join("sub")).unwrap(),
        (1100., 700.),
        |_| {},
    );
    let p = pane(cx, &fx);
    let at = |cx: &mut TestAppContext| p.read_with(cx, |p, _| p.state.path().to_string());
    let sub = s(&fx.root.join("sub"));
    p.update(cx, |p, cx| p.navigate(&sub, cx));
    settle(cx, &fx);
    let back = p.read_with(cx, |p, _| p.nav_focus(0).clone());
    assert!(tab_until(cx, &fx, "tab", |w, _| back.is_focused(w)));
    key_event(cx, &fx, true, "space", false);
    let list = p.read_with(cx, |p, _| p.focus_handle_ref().clone());
    with_window(cx, &fx, move |w, cx| list.focus(w, cx));
    settle(cx, &fx);
    with_window(cx, &fx, move |w, cx| back.focus(w, cx));
    settle(cx, &fx);
    key_event(cx, &fx, false, "space", false);
    assert_eq!(at(cx), sub, "the blur disarmed Back");
    // A fresh press and release still presses.
    key_event(cx, &fx, true, "space", false);
    key_event(cx, &fx, false, "space", false);
    assert_eq!(at(cx), s(&fx.root), "Space pressed Back");
    // The window going inactive disarms it too (the press's release went
    // to another window).
    with_window(cx, &fx, |w, _| w.activate_window());
    settle(cx, &fx);
    assert!(with_window(cx, &fx, |w, _| w.is_window_active()));
    p.update(cx, |p, cx| p.navigate(&sub, cx));
    settle(cx, &fx);
    let back = p.read_with(cx, |p, _| p.nav_focus(0).clone());
    with_window(cx, &fx, {
        let back = back.clone();
        move |w, cx| back.focus(w, cx)
    });
    settle(cx, &fx);
    key_event(cx, &fx, true, "space", false);
    gpui_kit::VisualTestContext::from_window(fx.handle, cx).deactivate_window();
    settle(cx, &fx);
    assert!(!with_window(cx, &fx, |w, _| w.is_window_active()));
    with_window(cx, &fx, |w, _| w.activate_window());
    settle(cx, &fx);
    assert!(with_window(cx, &fx, move |w, _| back.is_focused(w)));
    key_event(cx, &fx, false, "space", false);
    assert_eq!(at(cx), sub, "the deactivation disarmed Back");
}

/// "short scrollport keeps four reachable slots" (DV-PR1-1): a List pane
/// under four slots tall keeps its 4-row columns and scrolls down to them:
/// PIX-2(l): `use-list-columns` sizes the flow from the scroller's
/// `contentRect`, its padding box less the 6px padding and the 8px
/// horizontal bar `overflow-x: scroll` always shows (`::-webkit-scrollbar
/// { height: 8px }`): rows = floor((height - 12 - 8) / 30). The shell
/// counted the bar's 8px as room, so in 8 of every 30px of pane height a
/// column held one row more than the WebView's (peek-list: portrait.png
/// ended column 1).
#[gpui_kit::test]
fn a_list_column_leaves_the_horizontal_bar_its_8px(cx: &mut TestAppContext) {
    let fx = fixture(cx, 100, (1100., 700.), |_| {});
    run(cx, &fx, CommandId::ViewList);
    for height in 600..630 {
        cx.simulate_window_resize(fx.handle, size(px(1100.), px(height as f32)));
        settle(cx, &fx);
        let pane = f32::from(list_box(cx, &fx).size.height);
        let want = (((pane - 12. - 8.) / 30.).floor() as usize).max(4);
        assert_eq!(flow_rows(cx, &fx), want, "a {pane}px pane");
    }
}

/// the arrows reveal the fourth row inside the pane, a vertical wheel
/// scrolls the rows down (not the columns sideways), and a taller window
/// flows at the new height with no vertical offset.
#[gpui_kit::test]
fn a_short_list_pane_scrolls_down_to_its_fourth_row(cx: &mut TestAppContext) {
    let fx = fixture(cx, 100, (1100., 700.), |_| {});
    run(cx, &fx, CommandId::ViewList);
    // Shrink the window until the list is under four slots (plus padding).
    let mut height = 400.;
    loop {
        cx.simulate_window_resize(fx.handle, size(px(1100.), px(height)));
        settle(cx, &fx);
        if f32::from(list_box(cx, &fx).size.height) < 4. * 30. + 12. - 20. {
            break;
        }
        height -= 20.;
        assert!(height > 100., "the list never got short");
    }
    let list = list_box(cx, &fx);
    assert_eq!(flow_rows(cx, &fx), 4, "the 4-row floor");
    let bar = find(cx, &fx, "list-vbar").expect("a vertical scroller");
    assert!(bar.size.height > px(0.));
    let at = entry(cx, &fx, &name(0)).unwrap().center();
    click(cx, &fx, at);
    for want in 1..=3 {
        keys(cx, &fx, "down");
        assert_eq!(cursor(cx, &fx), Some(want));
        let b = entry(cx, &fx, &name(want)).unwrap();
        assert!(
            b.top() >= list.top() - px(0.5) && b.bottom() <= list.bottom() + px(0.5),
            "row {want} revealed inside the pane: {b:?} in {list:?}"
        );
    }
    // Back to the top, then a vertical wheel scrolls the rows down.
    keys(cx, &fx, "home");
    let top = entry(cx, &fx, &name(0)).unwrap().top();
    let sideways = flow_offset(cx, &fx);
    wheel_px(cx, &fx, 0., 60.);
    assert!(
        entry(cx, &fx, &name(0)).unwrap().top() < top,
        "rows moved up"
    );
    assert_eq!(flow_offset(cx, &fx), sideways, "columns stayed");
    // Tall again: no vertical scroller and no vertical offset.
    cx.simulate_window_resize(fx.handle, size(px(1100.), px(700.)));
    settle(cx, &fx);
    assert!(flow_rows(cx, &fx) > 4);
    assert!(find(cx, &fx, "list-vbar").is_none());
    let list = list_box(cx, &fx);
    assert!(entry(cx, &fx, &name(0)).unwrap().top() >= list.top());
}

// ── Rename layout and ownership ────────────────────────────────────────────

fn draft(cx: &mut TestAppContext, p: &Entity<PaneView>) -> Option<String> {
    p.read_with(cx, |p, cx| p.edit_draft(cx))
}

fn editor_focused(cx: &mut TestAppContext, fx: &Fixture, p: &Entity<PaneView>) -> bool {
    let p = p.clone();
    with_window(cx, fx, move |w, cx| p.read(cx).edit_focused(w, cx))
}

fn select_name(cx: &mut TestAppContext, fx: &Fixture, name: &str) {
    let at = entry(cx, fx, name)
        .unwrap_or_else(|| panic!("{name} drawn"))
        .center();
    click(cx, fx, at);
}

const LONG_NAME: &str = "4F7F6867D2195D2B19EEB0C460017958AB54092BD604447A41A6C98250AB9034.jpeg";

/// `list-layout-stable.spec`, column flow and classic List: every entry of
/// a column has the column's width whatever its name's length, and an open
/// rename box holding a long name moves no entry in the next column.
#[gpui_kit::test]
fn a_long_name_or_an_open_rename_box_moves_no_list_column(cx: &mut TestAppContext) {
    for peek in [true, false] {
        let fx = fixture_with(
            cx,
            |root| {
                fs::write(root.join(format!("a-{LONG_NAME}")), "x").unwrap();
                for i in 0..60 {
                    fs::write(root.join(name(i)), "x").unwrap();
                }
            },
            (1100., 600.),
            |s| s.folder_peek = peek,
        );
        run(cx, &fx, CommandId::ViewList);
        let case = if peek { "column flow" } else { "classic" };
        let long = entry(cx, &fx, &format!("a-{LONG_NAME}")).unwrap();
        let short = entry(cx, &fx, &name(0)).unwrap();
        // Equal tracks (a flex split may round half a pixel apart).
        assert!(
            (long.size.width - short.size.width).abs() <= px(1.),
            "{case}: equal slots: {long:?} / {short:?}"
        );
        let lefts = |cx: &mut TestAppContext| -> Vec<Pixels> {
            (0..60)
                .filter_map(|i| entry(cx, &fx, &name(i)).map(|b| b.left()))
                .collect()
        };
        let before = lefts(cx);
        assert!(
            before.iter().any(|&l| l > long.left() + px(5.)),
            "{case}: two columns of entries"
        );
        select_name(cx, &fx, &format!("a-{LONG_NAME}"));
        keys(cx, &fx, "f2");
        keys(cx, &fx, &common::field_chord("ctrl-a"));
        type_text(cx, &fx, &format!("{LONG_NAME}-{LONG_NAME}"));
        let p = pane(cx, &fx);
        assert!(draft(cx, &p).is_some(), "{case}: the box is open");
        assert_eq!(lefts(cx), before, "{case}: nothing moved");
        keys(cx, &fx, "escape");
    }
}

/// `tiles-rename-no-shift.spec`: starting a rename in Tiles moves no other
/// tile, and the box of a tile at the pane's left edge is not cropped by
/// it, even holding a long name.
#[gpui_kit::test]
fn a_tiles_rename_moves_no_tile_and_stays_inside_the_pane(cx: &mut TestAppContext) {
    let fx = fixture(cx, 30, (720., 640.), |_| {});
    run(cx, &fx, CommandId::ViewTiles);
    let tops = |cx: &mut TestAppContext| -> Vec<(Pixels, Pixels)> {
        (0..30)
            .filter_map(|i| entry(cx, &fx, &name(i)).map(|b| (b.left(), b.top())))
            .collect()
    };
    let before = tops(cx);
    let first_top = before[0].1;
    assert!(
        before.iter().any(|&(_, t)| t > first_top + px(5.)),
        "two rows of tiles"
    );
    select_name(cx, &fx, &name(0));
    keys(cx, &fx, "f2");
    assert!(find(cx, &fx, "rename-editor").is_some(), "the box shows");
    assert_eq!(tops(cx), before, "no tile moved");
    type_text(
        cx,
        &fx,
        "luca-micheli-r9RW20TrQ0Y-unsplash-a-long-enough-name",
    );
    assert_eq!(tops(cx), before, "a long name moves none either");
    let editor = find(cx, &fx, "rename-editor").unwrap();
    let list = list_box(cx, &fx);
    assert!(
        editor.left() >= list.left() - px(1.) && editor.right() <= list.right() + px(1.),
        "{editor:?} inside {list:?}"
    );
}

/// RN-R2 (`TileSurface.svelte`, "While renaming, hide the selection accent
/// underline"): `.tile-item.selected:has(.tile-rename)` sets
/// `border-bottom-color: transparent`, so no accent bar is drawn under the
/// #2261 deleted the 3px bottom accent bar on tiles in favour of soft-fill
/// selection with an even 1px border; renaming a selected tile still shows
/// its rename box cleanly without any bottom accent bar, and Escape restores
/// the selected soft fill.
#[gpui_kit::test]
fn a_tiles_rename_hides_the_selected_tiles_bottom_bar(cx: &mut TestAppContext) {
    use common::paint::{same, top_paint, Paint};
    let fx = fixture(cx, 12, (1100., 700.), |_| {});
    run(cx, &fx, CommandId::ViewTiles);
    select_name(cx, &fx, &name(1));
    let accent = cx.read(|cx| {
        explorer_gpui::ui::theme::hsla(explorer_gpui::ui::theme::Tokens::get(cx).t.accent)
    });
    let bottom_is_accent = |cx: &mut TestAppContext| -> bool {
        let tile = entry(cx, &fx, &name(1)).expect("the tile");
        let p = point(f32::from(tile.center().x), f32::from(tile.bottom()) - 1.5);
        let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
        matches!(top_paint(&quads, scale, p), Some(Paint::Solid(c)) if same(c, accent))
    };
    assert!(!bottom_is_accent(cx), "selected: no 3px accent bar (#2261)");
    keys(cx, &fx, "f2");
    assert!(find(cx, &fx, "rename-editor").is_some(), "the box shows");
    assert!(!bottom_is_accent(cx), "renaming: no bar under the box");
    keys(cx, &fx, "escape");
    assert!(find(cx, &fx, "rename-editor").is_none(), "the box is gone");
    assert!(
        !bottom_is_accent(cx),
        "after Escape: still soft-fill, no bar"
    );
}

/// PX6-N11 (`PX6-N6a`): a hovered tile keeps its hover fill while keys
/// are typed, as WebKit's `:hover` follows the pointer whatever the last
/// input was; GPUI dropped it after any key until the mouse moved.
#[gpui_kit::test]
fn a_tiles_hover_fill_survives_typing(cx: &mut TestAppContext) {
    use common::paint::{same, top_paint, Paint};
    let fx = fixture(cx, 12, (1100., 700.), |_| {});
    run(cx, &fx, CommandId::ViewTiles);
    select_name(cx, &fx, &name(0));
    let hover = cx.read(|cx| explorer_gpui::ui::theme::Tokens::get(cx).c(|t| t.hover));
    let tile = entry(cx, &fx, &name(2)).expect("the tile");
    with_window(cx, &fx, |w, cx| {
        w.dispatch_event(
            gpui_kit::MouseMoveEvent {
                position: tile.center(),
                pressed_button: None,
                modifiers: gpui_kit::Modifiers::default(),
            }
            .to_platform_input(),
            cx,
        );
    });
    settle(cx, &fx);
    let lit = |cx: &mut TestAppContext| -> bool {
        // Inside the tile's box, clear of its icon and name.
        let p = point(f32::from(tile.left()) + 4., f32::from(tile.top()) + 4.);
        let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
        matches!(top_paint(&quads, scale, p), Some(Paint::Solid(c)) if same(c, hover))
    };
    assert!(lit(cx), "the pointer's tile takes the hover fill");
    // Type-ahead to another tile: keys, no pointer move.
    keys(cx, &fx, "f i l e");
    assert!(lit(cx), "the hover fill stays while typing");
    keys(cx, &fx, "down");
    assert!(lit(cx), "and after an arrow key");
    // Once the pointer has left the window nothing is under it: typing
    // keeps the tile unlit (WebKit clears `:hover` on leave).
    with_window(cx, &fx, |w, cx| {
        w.dispatch_event(
            gpui_kit::PlatformInput::MouseExited(gpui_kit::MouseExitEvent {
                position: tile.center(),
                pressed_button: None,
                modifiers: gpui_kit::Modifiers::default(),
            }),
            cx,
        );
    });
    settle(cx, &fx);
    keys(cx, &fx, "f");
    assert!(!lit(cx), "no hover once the pointer has left the window");
}

/// KIT-C1-R4: an open menu lays a window-wide backdrop
/// (`.context-menu-backdrop`, `position: fixed; inset: 0`): a row under
/// the pointer outside the card takes no hover fill; a left press there
/// only closes the menu, selecting nothing; a right press there closes it
/// and opens the menu again for that row (`oncontextmenu` re-dispatches
/// the press a frame later), and with no menu open the row lights again.
#[gpui_kit::test]
fn an_open_menus_backdrop_keeps_the_list_under_it_unlit_and_unpressed(cx: &mut TestAppContext) {
    use common::paint::{same, top_paint, Paint};
    let fx = fixture(cx, 20, (1100., 700.), |_| {});
    select_name(cx, &fx, &name(0));
    let hover = cx.read(|cx| explorer_gpui::ui::theme::Tokens::get(cx).c(|t| t.hover));
    let row = entry(cx, &fx, &name(12)).expect("a row far below the menu");
    // Left of the menu, which opens at the press in row 0's middle.
    let probe = point(row.left() + px(40.), row.center().y);
    let move_to = |cx: &mut TestAppContext, at: Point<Pixels>| {
        mouse(
            cx,
            &fx,
            gpui_kit::MouseMoveEvent {
                position: at,
                pressed_button: None,
                modifiers: Modifiers::default(),
            }
            .to_platform_input(),
        )
    };
    let lit_row = |cx: &mut TestAppContext, row: Bounds<Pixels>| -> bool {
        let p = point(f32::from(row.left()) + 8., f32::from(row.top()) + 3.);
        let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
        matches!(top_paint(&quads, scale, p), Some(Paint::Solid(c)) if same(c, hover))
    };
    let lit = |cx: &mut TestAppContext| lit_row(cx, row);
    move_to(cx, probe);
    assert!(lit(cx), "with no menu the row takes the hover fill");
    let first = entry(cx, &fx, &name(0)).unwrap().center();
    right_click_at(cx, &fx, first);
    let menu = find(cx, &fx, "popup-menu").expect("the menu");
    assert!(
        !menu.contains(&probe),
        "the probe is off the card: {menu:?}"
    );
    move_to(cx, probe);
    assert!(!lit(cx), "under an open menu the row is not hovered");
    click(cx, &fx, probe);
    assert!(find(cx, &fx, "popup-menu").is_none(), "the press closed it");
    assert_eq!(
        selected_paths(cx, &fx),
        [s(&fx.root.join(name(0)))],
        "and selected nothing"
    );
    right_click_at(cx, &fx, first);
    assert!(find(cx, &fx, "popup-menu").is_some());
    // As the platform orders it: the press and release, then the next
    // frame's callbacks run before that frame is drawn (the test app
    // draws only after the closure).
    with_window(cx, &fx, |w, cx| {
        for down in [true, false] {
            let event = if down {
                gpui_kit::MouseDownEvent {
                    button: gpui_kit::MouseButton::Right,
                    position: probe,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                }
                .to_platform_input()
            } else {
                gpui_kit::MouseUpEvent {
                    button: gpui_kit::MouseButton::Right,
                    position: probe,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                }
                .to_platform_input()
            };
            w.dispatch_event(event, cx);
        }
        w.simulate_next_frame(cx);
    });
    settle(cx, &fx);
    let again = find(cx, &fx, "popup-menu").expect("a menu for the pressed row");
    assert!(
        (again.left() - probe.x).abs() <= px(1.),
        "opened at the press: {again:?}"
    );
    assert_eq!(selected_paths(cx, &fx), [s(&fx.root.join(name(12)))]);
    keys(cx, &fx, "escape");
    let next = entry(cx, &fx, &name(14)).unwrap();
    move_to(cx, point(next.left() + px(40.), next.center().y));
    assert!(lit_row(cx, next), "rows light again once the menu is gone");
}

/// The pane's layout invariants hold with the rename box open over it.
fn clean_while_renaming(cx: &mut TestAppContext, fx: &Fixture, tag: &str) {
    let p = pane(cx, fx);
    let surface = cx
        .update_window(fx.handle, |_, w, cx| {
            common::layout::pane_surface(w, p.read(cx), cx)
        })
        .unwrap();
    common::layout::assert_clean(&surface, tag);
}

/// A:181 (`EntryName.svelte` `autoSizeRename`): a Details or List rename
/// box hugs the name, its text where the name's was (pulled left by its
/// 7px of border and padding), centred on the row, and grows rightward to
/// 340px over the neighbouring columns without moving a row.
#[gpui_kit::test]
fn a_rename_box_hugs_the_name_and_grows_over_the_next_columns(cx: &mut TestAppContext) {
    for view in [CommandId::ViewDetails, CommandId::ViewList] {
        let fx = fixture(cx, 3, (1100., 700.), |s| s.zoom_level = 125.);
        let z = 1.25;
        run(cx, &fx, view);
        let below = entry(cx, &fx, &name(1)).unwrap();
        select_name(cx, &fx, &name(0));
        keys(cx, &fx, "f2");
        let row = entry(cx, &fx, &name(0)).unwrap();
        let anchor = find(cx, &fx, "rename-anchor").expect("the name's place");
        let short = find(cx, &fx, "rename-editor").expect("the box");
        let tag = format!("{view:?}");
        assert!(
            near(short.left(), anchor.left() - px(7. * z), 1.0),
            "{tag}: the text stays put: {short:?} from {anchor:?}"
        );
        assert!(
            near(short.center().y, row.center().y, 1.0),
            "{tag}: centred on {row:?}: {short:?}"
        );
        assert!(
            short.size.width >= px(32. * z) && short.size.width < px(160. * z),
            "{tag}: hugs file-0000.md: {short:?}"
        );
        type_text(
            cx,
            &fx,
            "a-name-long-enough-to-run-well-past-the-name-column-and-the-box-cap",
        );
        let long = find(cx, &fx, "rename-editor").unwrap();
        assert!(
            near(long.size.width, px(340. * z), 1.0),
            "{tag}: capped at 340px: {long:?}"
        );
        assert!(
            near(long.left(), short.left(), 0.5),
            "{tag}: grows rightward"
        );
        if view == CommandId::ViewDetails {
            let column = find(cx, &fx, "col-cell-0").unwrap();
            assert!(
                long.right() > column.right(),
                "{tag}: over the next columns: {long:?} past {column:?}"
            );
        }
        assert_eq!(entry(cx, &fx, &name(1)), Some(below), "{tag}: no row moved");
        clean_while_renaming(cx, &fx, &tag);
        keys(cx, &fx, "enter");
        assert!(
            fx.root
                .join("a-name-long-enough-to-run-well-past-the-name-column-and-the-box-cap.md")
                .exists(),
            "{tag}: Enter commits"
        );
    }
}

/// A:181 (`.rename-input`: 13px type, `padding: 2px 6px`, a 1px border,
/// `margin: -3px 0`): a Details or List rename box is one 21.75px line tall
/// at every zoom, centred on its row and inside it, so it never spills
/// into the rows beside it.
#[gpui_kit::test]
fn a_rename_box_is_one_line_tall_inside_its_row(cx: &mut TestAppContext) {
    use explorer_gpui::domain::naming::{RENAME_BOX_HEIGHT, RENAME_LINE};
    for zoom in [100f32, 125., 150.] {
        for view in [CommandId::ViewDetails, CommandId::ViewList] {
            let fx = fixture(cx, 5, (1100., 700.), |s| s.zoom_level = zoom.into());
            let z = zoom / 100.;
            let tag = format!("{view:?} at {zoom}%");
            run(cx, &fx, view);
            // Near the row's start: a Details row at 150% is wider than
            // the window.
            let at = entry(cx, &fx, &name(1)).unwrap();
            click(cx, &fx, point(at.left() + px(40.), at.center().y));
            keys(cx, &fx, "f2");
            let row = entry(cx, &fx, &name(1)).unwrap();
            let above = entry(cx, &fx, &name(0)).unwrap();
            let below = entry(cx, &fx, &name(2)).unwrap();
            let edit = find(cx, &fx, "rename-editor").expect("the box");
            // Its line, padding and border at this zoom, each a whole
            // logical pixel as every length the port scales (`Tokens::px`).
            let r = |v: f32| (v * z).round();
            let tall = r(RENAME_LINE) + 2.0 * r(2.0) + 2.0 * r(1.0);
            assert!(
                near(edit.size.height, px(tall), 0.01),
                "{tag}: {tall} tall ({RENAME_BOX_HEIGHT} design px), not {:?}",
                edit.size.height
            );
            assert!(
                near(edit.center().y, row.center().y, 1.0),
                "{tag}: centred on {row:?}: {edit:?}"
            );
            assert!(
                edit.top() >= row.top() - px(0.5) && edit.bottom() <= row.bottom() + px(0.5),
                "{tag}: inside {row:?}: {edit:?}"
            );
            if view == CommandId::ViewDetails {
                assert!(edit.top() >= above.bottom() - px(0.5), "{tag}: {above:?}");
                assert!(edit.bottom() <= below.top() + px(0.5), "{tag}: {below:?}");
            }
            clean_while_renaming(cx, &fx, &tag);
            keys(cx, &fx, "escape");
        }
    }
}

/// A floating rename box is clipped as the WebView's list scroller clips
/// it: a long draft runs past the pane's edge (here into the preview) but
/// is painted only inside the pane, and a row scrolled under the Details
/// header takes its box out of sight with it.
#[gpui_kit::test]
fn a_rename_box_is_clipped_to_the_list(cx: &mut TestAppContext) {
    let long = "a-name-long-enough-to-run-well-past-the-name-column-and-the-box-cap";
    for view in [CommandId::ViewDetails, CommandId::ViewList] {
        let fx = fixture(cx, 60, (900., 600.), |s| {
            s.zoom_level = 100.;
            s.show_preview_pane = true;
            s.preview_pane_width = 400.;
        });
        let tag = format!("{view:?}");
        run(cx, &fx, view);
        assert!(
            find(cx, &fx, "preview-pane").is_some(),
            "{tag}: the preview"
        );
        let area = list_box(cx, &fx);
        // The second row, or in List the entry starting nearest the pane's
        // right edge.
        let target = (1..60)
            .filter_map(|i| entry(cx, &fx, &name(i)).map(|b| (i, b)))
            .filter(|(_, b)| b.left() < area.right() - px(60.))
            .max_by(|a, b| a.1.left().partial_cmp(&b.1.left()).unwrap())
            .filter(|_| view == CommandId::ViewList)
            .map_or(1, |(i, _)| i);
        // Near the entry's start: a Details row runs under the preview.
        let at = entry(cx, &fx, &name(target)).unwrap();
        click(cx, &fx, point(at.left() + px(30.), at.center().y));
        keys(cx, &fx, "f2");
        type_text(cx, &fx, long);
        let edit = find(cx, &fx, "rename-editor").unwrap();
        assert!(
            edit.right() > area.right() + px(20.),
            "{tag}: the box runs past the pane: {edit:?} in {area:?}"
        );
        let clip = pane(cx, &fx)
            .read_with(cx, |p, _| p.rename_box_clip())
            .expect("the box was painted");
        assert!(
            clip.right() <= area.right() + px(0.5),
            "{tag}: painted only inside the pane: {clip:?} in {area:?}"
        );
        assert!(
            clip.intersect(&edit).size.width > px(0.),
            "{tag}: and painted there: {clip:?}"
        );
        if view == CommandId::ViewDetails {
            let header = find(cx, &fx, "details-header").unwrap();
            assert!(
                clip.top() >= header.bottom() - px(0.5),
                "{tag}: never over the header: {clip:?} under {header:?}"
            );
            // Its row scrolled up under the header until only the box's
            // bottom edge shows: its line of text is out of sight.
            wheel_px(cx, &fx, 0., f32::from(edit.bottom() - header.bottom()) - 2.);
            let edit = find(cx, &fx, "rename-editor").expect("still drawn");
            assert!(
                near(edit.bottom(), header.bottom() + px(2.), 0.6),
                "{tag}: scrolled under the header: {edit:?}"
            );
            let shown = |cx: &mut TestAppContext, id: &'static str| {
                with_window(cx, &fx, |w, _| w.try_find(id).map(|e| e.visible()))
            };
            assert_eq!(shown(cx, "rename-editor"), Some(true), "{tag}: its edge");
            assert_eq!(
                shown(cx, "rename-line"),
                Some(false),
                "{tag}: its text is under the header"
            );
            assert_eq!(
                pane(cx, &fx)
                    .read_with(cx, |p, cx| p.edit_draft(cx))
                    .as_deref(),
                Some(format!("{long}.md").as_str()),
                "{tag}: still editing"
            );
        }
        clean_while_renaming(cx, &fx, &tag);
    }
}

/// The rename box is clipped by the list's scroller, not its name cell
/// (the WebView lifts the cell's overflow while renaming,
/// `FileItem.svelte`): it is painted over the next columns to the list's
/// edge, and a press on that part stays in the field rather than falling
/// through to the row (which would commit the rename).
#[gpui_kit::test]
fn a_rename_box_overflows_its_name_cell_to_the_lists_edge(cx: &mut TestAppContext) {
    let long = "a-name-long-enough-to-run-well-past-the-name-column-and-the-box-cap";
    for (view, peek) in [
        (CommandId::ViewDetails, true),
        (CommandId::ViewList, true),
        (CommandId::ViewList, false),
    ] {
        let fx = fixture(cx, 3, (1300., 700.), |s| {
            s.zoom_level = 100.;
            s.folder_peek = peek;
        });
        let tag = format!("{view:?}, peek {peek}");
        run(cx, &fx, view);
        let area = list_box(cx, &fx);
        let at = entry(cx, &fx, &name(0)).unwrap();
        click(cx, &fx, point(at.left() + px(30.), at.center().y));
        keys(cx, &fx, "f2");
        let cell = find(cx, &fx, "rename-anchor").expect("the name's place");
        type_text(cx, &fx, long);
        let edit = find(cx, &fx, "rename-editor").unwrap();
        assert!(
            edit.right() > cell.right() + px(60.),
            "{tag}: {edit:?} past {cell:?}"
        );
        let clip = pane(cx, &fx)
            .read_with(cx, |p, _| p.rename_box_clip())
            .expect("painted");
        assert!(
            clip.right() >= edit.right(),
            "{tag}: the whole box is painted, not cut at the name cell: {clip:?}, {edit:?} in {area:?}"
        );
        assert!(
            clip.right() <= area.right() + px(0.5) && clip.left() >= area.left() - px(0.5),
            "{tag}: and still inside the list: {clip:?} in {area:?}"
        );
        // A press on the part past the name cell places the caret.
        click(cx, &fx, point(edit.right() - px(10.), edit.center().y));
        let p = pane(cx, &fx);
        assert_eq!(
            draft(cx, &p).as_deref(),
            Some(format!("{long}.md").as_str()),
            "{tag}: still renaming"
        );
        assert!(
            editor_focused(cx, &fx, &p),
            "{tag}: the field keeps the keyboard"
        );
        clean_while_renaming(cx, &fx, &tag);
    }
}

/// A Tiles rename box that grows past the list's bottom edge (a tile on
/// the last visible row, and the last row of all) is scrolled into view,
/// so no part of the live field is clipped and a press on its lower lines
/// places the caret rather than falling through and committing (PV-a2
/// review round 3; the WebView's box is absolutely placed in the scroller,
/// whose overflow can be scrolled to).
#[gpui_kit::test]
fn a_tall_tiles_rename_box_is_scrolled_into_view(cx: &mut TestAppContext) {
    let long = "a-long-tile-name-that-wraps-".repeat(8);
    for last in [false, true] {
        let fx = fixture(cx, 60, (720., 520.), |s| s.zoom_level = 100.);
        let tag = if last {
            "the last row"
        } else {
            "the last visible row"
        };
        run(cx, &fx, CommandId::ViewTiles);
        let list = list_box(cx, &fx);
        let target = if last {
            name(59)
        } else {
            let shown: Vec<(usize, Bounds<Pixels>)> = (0..60)
                .filter_map(|i| entry(cx, &fx, &name(i)).map(|b| (i, b)))
                .filter(|(_, b)| b.bottom() <= list.bottom())
                .collect();
            let (i, _) = shown
                .iter()
                .max_by(|a, b| a.1.top().partial_cmp(&b.1.top()).unwrap())
                .expect("a visible tile");
            name(*i)
        };
        if last {
            keys(cx, &fx, "end");
        } else {
            select_name(cx, &fx, &target);
        }
        keys(cx, &fx, "f2");
        type_text(cx, &fx, &long);
        // The field grows a line a frame; each frame places the box again.
        let mut edit = find(cx, &fx, "rename-editor").expect("the box");
        for _ in 0..60 {
            settle(cx, &fx);
            let now = find(cx, &fx, "rename-editor").expect("the box");
            if now == edit {
                break;
            }
            edit = now;
        }
        assert!(edit.size.height > px(120.), "{tag}: it grew: {edit:?}");
        let clip = pane(cx, &fx)
            .read_with(cx, |p, _| p.rename_box_clip())
            .expect("painted");
        assert!(
            edit.bottom() <= clip.bottom() + px(0.5) && edit.top() >= clip.top() - px(0.5),
            "{tag}: the whole box shows: {edit:?} in {clip:?}"
        );
        click(cx, &fx, point(edit.center().x, edit.bottom() - px(6.)));
        let p = pane(cx, &fx);
        assert_eq!(
            draft(cx, &p).as_deref(),
            Some(format!("{long}.md").as_str()),
            "{tag}: still renaming"
        );
        assert!(
            editor_focused(cx, &fx, &p),
            "{tag}: the field keeps the keyboard"
        );
    }
}

/// A:181: a Tiles rename box is centred 2px above the name, 64 to 200px
/// wide, then wraps and grows in height (the tile keeps its own); an edge
/// tile's box stays 8px inside the pane; a line break typed or pasted
/// joins the name (one line), and Enter commits.
#[gpui_kit::test]
fn a_tiles_rename_box_is_centred_and_wraps_past_200px(cx: &mut TestAppContext) {
    let fx = fixture(cx, 30, (720., 640.), |s| s.zoom_level = 100.);
    run(cx, &fx, CommandId::ViewTiles);
    let list = list_box(cx, &fx);
    let lefts: Vec<Pixels> = (0..30)
        .filter_map(|i| entry(cx, &fx, &name(i)).map(|b| b.left()))
        .collect();
    let middle = (0..30)
        .find(|&i| lefts[i] > lefts[0] + px(5.) && lefts.get(i + 1).is_some_and(|&l| l > lefts[i]))
        .expect("a tile between others");
    select_name(cx, &fx, &name(middle));
    keys(cx, &fx, "f2");
    let anchor = find(cx, &fx, "rename-anchor").expect("the name's place");
    let short = find(cx, &fx, "rename-editor").expect("the box");
    assert!(
        near(short.center().x, anchor.center().x, 1.0),
        "centred: {short:?} on {anchor:?}"
    );
    assert!(
        near(short.top(), anchor.top() - px(2.), 1.0),
        "2px up: {short:?}"
    );
    assert!(
        short.size.width >= px(64.) && short.size.width < px(200.),
        "{short:?}"
    );
    type_text(cx, &fx, "a long tile name that has to wrap onto more lines");
    let long = find(cx, &fx, "rename-editor").unwrap();
    assert!(near(long.size.width, px(200.), 1.0), "capped: {long:?}");
    assert!(
        long.size.height > short.size.height + px(10.),
        "it wraps and grows: {short:?} then {long:?}"
    );
    clean_while_renaming(cx, &fx, "tiles, a wrapped box");
    // A pasted break joins the name (one line).
    let p = pane(cx, &fx);
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("-x\ny".into()));
    keys(cx, &fx, &common::field_chord("ctrl-v"));
    let typed = draft(cx, &p).unwrap();
    assert!(!typed.contains('\n'), "one line: {typed:?}");
    assert!(typed.contains("lines-xy"), "{typed:?}");
    // Enter commits, with Shift too (the WebView's Enter, any modifier).
    keys(cx, &fx, "shift-enter");
    assert!(
        fx.root
            .join("a long tile name that has to wrap onto more lines-xy.md")
            .exists(),
        "committed: {:?}",
        draft(cx, &p)
    );
    // The first tile's box keeps 8px inside the pane.
    select_name(cx, &fx, &name(0));
    keys(cx, &fx, "f2");
    type_text(
        cx,
        &fx,
        "another name long enough to be wider than its tile",
    );
    let edge = find(cx, &fx, "rename-editor").unwrap();
    assert!(
        edge.left() >= list.left() + px(7.),
        "{edge:?} inside {list:?}"
    );
    keys(cx, &fx, "escape");
}

/// One typed character as the platform delivers it (handled, its effects
/// flushed), then exactly one frame: what the user sees on the keystroke's
/// own frame. Nothing settles, so a box that puts itself right a frame
/// later is caught.
fn type_one_frame(cx: &mut TestAppContext, fx: &Fixture, ch: char) {
    let text = ch.to_string();
    with_window(cx, fx, move |w, cx| {
        let mut key = gpui_kit::Keystroke::parse_with_os(&text, cx.platform_info().os).unwrap();
        key.key_char = Some(text.clone());
        w.dispatch_keystroke(key, cx);
    });
    with_window(cx, fx, |w, cx| w.render_frame(cx));
}

fn edit_lines(cx: &mut TestAppContext, p: &Entity<PaneView>) -> Vec<String> {
    p.read_with(cx, |p, cx| p.edit_lines(cx))
        .expect("an open editor")
}

/// The Tiles files around `hylian-crest.png`, so its tile has neighbours.
fn crest_fixture(cx: &mut TestAppContext, zoom: f64) -> Fixture {
    fixture_with(
        cx,
        |root| {
            for n in [
                "aa-moss.png",
                "bb-reed.png",
                "hylian-crest.png",
                "kk-fern.png",
                "zz-pine.png",
            ] {
                fs::write(root.join(n), "x").unwrap();
            }
        },
        (1100., 640.),
        |s| s.zoom_level = zoom,
    )
}

/// [`crest_fixture`] at a tile size.
fn crest_fixture_sized(cx: &mut TestAppContext, zoom: f64, size: &'static str) -> Fixture {
    fixture_with(
        cx,
        |root| {
            for n in [
                "aa-moss.png",
                "bb-reed.png",
                "hylian-crest.png",
                "kk-fern.png",
                "zz-pine.png",
            ] {
                fs::write(root.join(n), "x").unwrap();
            }
        },
        (1100., 640.),
        move |s| {
            s.zoom_level = zoom;
            s.thumbnail_size = size.into();
        },
    )
}

/// RN (the user's recording: renaming `hylian-crest.png` in Tiles): on the
/// frame of every keystroke the box stays centred on its tile (the
/// WebView's `left: 50%; translateX(-50%)`), so it never jumps sideways;
/// it is as wide as `autoSizeRename` makes it for that draft (64-200px,
/// growing evenly both ways, never narrower than before); a name that fits
/// stays on one line, so `png` is never broken; its height never changes;
/// and while its width holds, nothing about it moves.
#[gpui_kit::test]
fn a_tiles_rename_box_holds_still_on_every_keystroke(cx: &mut TestAppContext) {
    for zoom in [100f64, 150.] {
        let fx = crest_fixture(cx, zoom);
        let z = zoom as f32 / 100.;
        run(cx, &fx, CommandId::ViewTiles);
        let tile = entry(cx, &fx, "hylian-crest.png").expect("the tile");
        select_name(cx, &fx, "hylian-crest.png");
        keys(cx, &fx, "f2");
        let p = pane(cx, &fx);
        let anchor = find(cx, &fx, "rename-anchor").expect("the name's place");
        let opened = find(cx, &fx, "rename-editor").expect("the box");
        assert_eq!(
            edit_lines(cx, &p),
            ["hylian-crest.png"],
            "{zoom}%: opens on one line"
        );
        // The first keystroke replaces the selected stem: `h.png`.
        let mut last: Option<Bounds<Pixels>> = None;
        for (i, ch) in "hylian-crest".chars().enumerate() {
            type_one_frame(cx, &fx, ch);
            let tag = format!("{zoom}%, keystroke {i} ({ch:?})");
            let now = find(cx, &fx, "rename-editor").expect("the box");
            let (text, first, settled) =
                p.read_with(cx, |p, _| p.rename_box_first_drawn()).unwrap();
            assert_eq!(Some(text), draft(cx, &p), "{tag}");
            assert_eq!(
                first, settled,
                "{tag}: drawn in its place on the keystroke's own frame"
            );
            let lines = edit_lines(cx, &p);
            assert_eq!(lines.len(), 1, "{tag}: one line, png kept whole: {lines:?}");
            assert!(
                near(now.center().x, anchor.center().x, 0.5),
                "{tag}: centred on its tile: {now:?} on {anchor:?}"
            );
            assert!(
                near(now.top(), opened.top(), 0.5),
                "{tag}: no vertical move"
            );
            assert!(
                near(now.size.height, opened.size.height, 0.5),
                "{tag}: one line tall: {now:?}"
            );
            assert!(
                now.size.width >= px(64. * z) - px(0.5) && now.size.width <= px(200. * z) + px(0.5),
                "{tag}: 64-200px: {now:?}"
            );
            if let Some(last) = last {
                assert!(
                    now.size.width >= last.size.width - px(0.5),
                    "{tag}: a longer draft never narrows the box: {last:?} then {now:?}"
                );
                if near(now.size.width, last.size.width, 0.5) {
                    assert_eq!(now, last, "{tag}: the same width, the same box");
                }
            }
            if now.size.width <= tile.size.width {
                assert!(
                    now.left() >= tile.left() - px(0.5) && now.right() <= tile.right() + px(0.5),
                    "{tag}: as narrow as its tile, it stays on it: {now:?} in {tile:?}"
                );
            }
            last = Some(now);
        }
        assert_eq!(draft(cx, &p).as_deref(), Some("hylian-crest.png"));
        // The text lays out as wide as the widest box, but only the box
        // takes a press: one just past its edge is a press elsewhere,
        // which ends the edit (`EntryName.svelte`'s pointerdown).
        let edge = last.unwrap();
        click(cx, &fx, point(edge.right() + px(12. * z), edge.center().y));
        assert_eq!(
            draft(cx, &p),
            None,
            "{zoom}%: a press past the box ends the edit"
        );
    }
}

/// RN, Details and List: on every keystroke's own frame the one-line box
/// keeps its left edge and height and grows only rightward (32-340px,
/// `autoSizeRename`), and the draft's first character stays where it was
/// (its text never scrolls while the box can still grow to fit it).
#[gpui_kit::test]
fn a_row_rename_box_holds_still_on_every_keystroke(cx: &mut TestAppContext) {
    for zoom in [100f64, 150.] {
        for view in [CommandId::ViewDetails, CommandId::ViewList] {
            let fx = crest_fixture(cx, zoom);
            let z = zoom as f32 / 100.;
            run(cx, &fx, view);
            select_name(cx, &fx, "hylian-crest.png");
            keys(cx, &fx, "f2");
            let p = pane(cx, &fx);
            let opened = find(cx, &fx, "rename-editor").expect("the box");
            let start = p.read_with(cx, |p, cx| p.edit_text_start(cx)).unwrap();
            let mut last = opened;
            for (i, ch) in "hylian-crest of the kingdom, kept whole"
                .chars()
                .enumerate()
            {
                type_one_frame(cx, &fx, ch);
                let tag = format!("{view:?} at {zoom}%, keystroke {i} ({ch:?})");
                let now = find(cx, &fx, "rename-editor").expect("the box");
                let (_, first, settled) =
                    p.read_with(cx, |p, _| p.rename_box_first_drawn()).unwrap();
                assert_eq!(first, settled, "{tag}: drawn in its place on its own frame");
                assert!(
                    near(now.left(), opened.left(), 0.5),
                    "{tag}: {now:?} from {opened:?}"
                );
                assert!(near(now.top(), opened.top(), 0.5), "{tag}: {now:?}");
                assert!(
                    near(now.size.height, opened.size.height, 0.5),
                    "{tag}: {now:?}"
                );
                assert!(
                    now.size.width >= px(32. * z) - px(0.5)
                        && now.size.width <= px(340. * z) + px(0.5),
                    "{tag}: 32-340px: {now:?}"
                );
                if i > 0 {
                    assert!(
                        now.size.width >= last.size.width - px(0.5),
                        "{tag}: never narrows: {last:?} then {now:?}"
                    );
                }
                if now.size.width < px(340. * z) - px(1.) {
                    let at = p.read_with(cx, |p, cx| p.edit_text_start(cx)).unwrap();
                    assert!(
                        near(at.left(), start.left(), 0.5),
                        "{tag}: the text does not scroll: {at:?} from {start:?}"
                    );
                }
                last = now;
            }
            assert!(near(last.size.width, px(340. * z), 1.0), "capped: {last:?}");
            keys(cx, &fx, "escape");
        }
    }
}

/// RN: a name too long for 200px wraps as the WebView's textarea does
/// (`word-break: break-word`): between words, the extension kept whole;
/// and on every keystroke's own frame the box is exactly as tall as its
/// lines (`overflow: hidden`, height grown to fit): never a line short of
/// its text, which is when the user saw a stray scrollbar thumb.
#[gpui_kit::test]
fn a_long_tiles_rename_wraps_between_words(cx: &mut TestAppContext) {
    for zoom in [100f64, 140.] {
        let z = zoom as f32 / 100.;
        let fx = crest_fixture(cx, zoom);
        run(cx, &fx, CommandId::ViewTiles);
        select_name(cx, &fx, "hylian-crest.png");
        keys(cx, &fx, "f2");
        let p = pane(cx, &fx);
        let one = find(cx, &fx, "rename-editor").unwrap();
        assert!(
            near(one.size.height, px(24. * z), 0.5),
            "{zoom}%: one row: {one:?}"
        );
        // `autoSizeRename` (`EntryName.svelte:167-168`): `scrollHeight + 2`,
        // the rows at 13px * 1.4 plus 2px padding each side; WebKit snaps
        // that padding box to device px and, zoomed in, reports one device
        // pixel more, truncated to CSS px; then the 1px edges.
        let tall_as = |rows: usize| {
            let device = ((rows as f32 * 18.2 + 4.) * z).round();
            let css = if z == 1.0 {
                device
            } else {
                ((device + 1.) / z + 0.01).floor()
            };
            px((css + 2.) * z)
        };
        // The stem is selected: typing replaces it, `.png` stays.
        for ch in "summer holiday photos from the old lake house".chars() {
            type_one_frame(cx, &fx, ch);
            let lines = edit_lines(cx, &p);
            let now = find(cx, &fx, "rename-editor").unwrap();
            let (_, first, last) = p.read_with(cx, |p, _| p.rename_box_first_drawn()).unwrap();
            assert_eq!(
                first, last,
                "{zoom}% {ch:?}: drawn in its place on the keystroke's own frame"
            );
            assert!(
                near(now.size.height, tall_as(lines.len()), 0.5),
                "{zoom}% {ch:?}: as tall as its lines: {now:?} for {lines:?}"
            );
            assert!(
                near(now.center().x, one.center().x, 0.5),
                "{zoom}% {ch:?}: centred"
            );
        }
        let lines = edit_lines(cx, &p);
        assert!(lines.len() >= 2, "{zoom}%: it wraps: {lines:?}");
        for l in &lines[..lines.len() - 1] {
            assert!(l.ends_with(' '), "{zoom}%: broken between words: {lines:?}");
        }
        assert!(
            lines.last().unwrap().ends_with("house.png"),
            "{zoom}%: {lines:?}"
        );
        let box_ = find(cx, &fx, "rename-editor").unwrap();
        assert!(
            near(box_.size.width, px(200. * z), 0.5),
            "{zoom}%: {box_:?}"
        );
        // A draft past the longest name a file can have (255 bytes; it is
        // refused on commit), in wide letters: every line shows, the box
        // never scrolls (no row cap short of it).
        keys(cx, &fx, &common::field_chord("ctrl-a"));
        type_text(cx, &fx, &format!("{}.png", "W".repeat(400)));
        let lines = edit_lines(cx, &p);
        let tall = find(cx, &fx, "rename-editor").unwrap();
        assert!(lines.len() > 12, "{zoom}%: {} lines", lines.len());
        assert!(
            near(tall.size.height, tall_as(lines.len()), 0.5),
            "{zoom}%: every line shows: {tall:?} for {} lines",
            lines.len()
        );
        keys(cx, &fx, "escape");
    }
}

/// The left and right of each drawn line of the open rename's draft
/// (window px), its trailing break space left out (CSS hangs it).
fn drawn_line_spans(cx: &mut TestAppContext, p: &Entity<PaneView>) -> Vec<(Pixels, Pixels)> {
    let lines = edit_lines(cx, p);
    let mut start = 0;
    let mut spans = Vec::new();
    for line in lines {
        let shown = line.trim_end();
        let first = shown.chars().next().map_or(0, char::len_utf8);
        let last = shown.chars().last().map_or(0, char::len_utf8);
        let end = start + shown.len();
        let (a, b) = p.read_with(cx, |p, cx| {
            (
                p.edit_range_bounds(start..start + first, cx),
                p.edit_range_bounds(end - last..end, cx),
            )
        });
        let (a, b) = (
            a.expect("first glyph laid out"),
            b.expect("last glyph laid out"),
        );
        spans.push((a.left(), b.right()));
        start += line.len();
    }
    spans
}

/// RN-R1: `.tile-rename { text-align: center }`. A one-line draft and
/// each wrapped line of a long one are centred in the box (the kit's
/// multi-line editor had no alignment; the vendored gpui-base gives its
/// rows one), and a click puts the caret on the glyph drawn under the
/// pointer, at both zooms.
#[gpui_kit::test]
fn a_tiles_rename_centres_every_line_and_a_click_lands_on_its_glyph(cx: &mut TestAppContext) {
    for zoom in [100f64, 150.] {
        let fx = crest_fixture(cx, zoom);
        run(cx, &fx, CommandId::ViewTiles);
        select_name(cx, &fx, "hylian-crest.png");
        keys(cx, &fx, "f2");
        let p = pane(cx, &fx);
        let centred = |cx: &mut TestAppContext, tag: &str| {
            let box_ = find(cx, &fx, "rename-editor").expect("the box");
            let spans = drawn_line_spans(cx, &p);
            for (i, (l, r)) in spans.iter().enumerate() {
                assert!(
                    near((*l + *r) / 2., box_.center().x, 1.0),
                    "{tag} at {zoom}%, line {i}: {l:?}..{r:?} centred in {box_:?}"
                );
                assert!(
                    *l >= box_.left() && *r <= box_.right(),
                    "{tag} at {zoom}%, line {i}: inside the box"
                );
            }
            spans
        };
        assert_eq!(centred(cx, "one line").len(), 1);
        keys(cx, &fx, &common::field_chord("ctrl-a"));
        type_text(cx, &fx, "summer holiday photos from the old lake house.png");
        let spans = centred(cx, "wrapped");
        assert!(spans.len() >= 2, "it wraps: {spans:?}");
        let widths: Vec<f32> = spans.iter().map(|(l, r)| f32::from(*r - *l)).collect();
        assert!(
            widths.windows(2).any(|w| (w[0] - w[1]).abs() > 4.),
            "lines of different widths start at different x: {spans:?}"
        );
        // A press on the left quarter of a glyph on the second line puts
        // the caret before that glyph.
        let lines = edit_lines(cx, &p);
        let at = lines[0].len() + 2;
        let glyph = p
            .read_with(cx, |p, cx| p.edit_range_bounds(at..at + 1, cx))
            .expect("laid out");
        let target = point(glyph.left() + glyph.size.width / 4., glyph.center().y);
        click(cx, &fx, target);
        assert_eq!(
            p.read_with(cx, |p, cx| p.edit_selection(cx)),
            Some(at..at),
            "{zoom}%: the caret goes where {glyph:?} is drawn"
        );
        keys(cx, &fx, "escape");
    }
}

/// TXT-R1: the Tiles box is a `<textarea>` (`white-space: pre-wrap`), whose
/// spaces at the end of a row hang past its edge: a space typed after a
/// word that just fills the row neither wraps that word down nor starts
/// the next row with spaces, and the next word starts the next row. The
/// row stays centred by its glyphs (RN-R1), at both zooms.
#[gpui_kit::test]
fn a_space_typed_at_a_full_tiles_rename_row_hangs(cx: &mut TestAppContext) {
    for zoom in [100f64, 150.] {
        let fx = crest_fixture(cx, zoom);
        run(cx, &fx, CommandId::ViewTiles);
        select_name(cx, &fx, "hylian-crest.png");
        keys(cx, &fx, "f2");
        let p = pane(cx, &fx);
        keys(cx, &fx, &common::field_chord("ctrl-a"));
        type_text(cx, &fx, "summer ");
        // A word of narrow glyphs grows until it no longer fits beside
        // "summer ", then gives one back: the row is full to within one
        // glyph narrower than a space.
        let mut full = String::from("summer ");
        loop {
            type_text(cx, &fx, "i");
            full.push('i');
            if edit_lines(cx, &p).len() > 1 {
                break;
            }
            assert!(full.len() < 200, "{zoom}%: the word never wrapped");
        }
        keys(cx, &fx, "backspace");
        full.pop();
        assert_eq!(
            edit_lines(cx, &p),
            vec![full.clone()],
            "{zoom}%: one full row"
        );
        let width = |cx: &mut TestAppContext, at: usize| {
            p.read_with(cx, |p, cx| p.edit_range_bounds(at..at + 1, cx))
                .expect("laid out")
                .size
                .width
        };
        let narrow = width(cx, full.len() - 1);
        type_text(cx, &fx, " ");
        assert!(
            width(cx, full.len()) >= narrow,
            "{zoom}%: the setup needs a space at least as wide as 'i'"
        );
        assert_eq!(
            edit_lines(cx, &p),
            vec![format!("{full} ")],
            "{zoom}%: the space hangs; the word stays on its row"
        );
        type_text(cx, &fx, "  next");
        assert_eq!(
            edit_lines(cx, &p),
            vec![format!("{full}   "), "next".to_string()],
            "{zoom}%: the spaces hang; the next row starts with the word"
        );
        let box_ = find(cx, &fx, "rename-editor").expect("the box");
        for (i, (l, r)) in drawn_line_spans(cx, &p).into_iter().enumerate() {
            assert!(
                near((l + r) / 2., box_.center().x, 1.0),
                "{zoom}%, row {i}: {l:?}..{r:?} centred in {box_:?}"
            );
        }
        keys(cx, &fx, "escape");
    }
}

/// The carets painted inside `within` (window px): 1px-wide quads at
/// least half a line tall, as each is drawn, clipped to its content mask
/// (an empty box when clipped out of sight).
fn painted_carets(
    cx: &mut TestAppContext,
    fx: &Fixture,
    within: Bounds<Pixels>,
) -> Vec<Bounds<f32>> {
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    let within = common::paint::f32_bounds(within);
    quads
        .iter()
        .filter_map(|q| {
            let f = |b: Bounds<gpui_kit::ScaledPixels>| {
                Bounds::new(
                    gpui_kit::point(b.origin.x.0 / scale, b.origin.y.0 / scale),
                    gpui_kit::size(b.size.width.0 / scale, b.size.height.0 / scale),
                )
            };
            let (b, mask) = (f(q.bounds), f(q.content_mask.bounds));
            let caret = b.size.width <= 1.5 && b.size.height >= 8.0;
            let inside = within.intersects(&b);
            (caret && inside).then(|| b.intersect(&mask))
        })
        .collect()
}

/// TXT-R7: a caret after spaces hanging past a full Tiles rename row stays
/// at the row's edge, inside the box's content area. Measured in headless
/// WebKit and Chromium: a `<textarea>`'s caret after three hung spaces is
/// on the content box's last pixel, where it is without them, not in the
/// padding. The editor clipped it out of sight past that edge.
#[gpui_kit::test]
fn the_caret_after_hung_spaces_stays_at_the_rows_edge(cx: &mut TestAppContext) {
    for zoom in [100f64, 150.] {
        let fx = crest_fixture(cx, zoom);
        run(cx, &fx, CommandId::ViewTiles);
        select_name(cx, &fx, "hylian-crest.png");
        keys(cx, &fx, "f2");
        let p = pane(cx, &fx);
        keys(cx, &fx, &common::field_chord("ctrl-a"));
        type_text(cx, &fx, "summer ");
        let mut full = String::from("summer ");
        loop {
            type_text(cx, &fx, "i");
            full.push('i');
            if edit_lines(cx, &p).len() > 1 {
                break;
            }
            assert!(full.len() < 200, "{zoom}%: the word never wrapped");
        }
        keys(cx, &fx, "backspace");
        full.pop();
        let box_ = find(cx, &fx, "rename-editor").expect("the box");
        let z = zoom as f32 / 100.;
        // `.rename-input`: a 1px border and 6px side padding.
        let content_right = f32::from(box_.right()) - 7. * z;
        let last = |cx: &mut TestAppContext| {
            p.read_with(cx, |p, cx| {
                p.edit_range_bounds(full.len() - 1..full.len(), cx)
            })
            .expect("laid out")
        };
        let glyph_end = f32::from(last(cx).right());
        type_text(cx, &fx, "   ");
        assert_eq!(edit_lines(cx, &p), vec![format!("{full}   ")], "{zoom}%");
        let carets = painted_carets(cx, &fx, box_);
        let [caret] = carets.as_slice() else {
            panic!("{zoom}%: one caret in the box, got {carets:?}");
        };
        assert!(
            caret.size.width > 0. && caret.size.height > 0.,
            "{zoom}%: the caret is drawn, not clipped: {caret:?}"
        );
        assert!(
            caret.right() <= content_right + 0.5 && caret.left() >= glyph_end - 0.5,
            "{zoom}%: {caret:?} between the word's end {glyph_end} and the content edge \
             {content_right}"
        );
        keys(cx, &fx, "escape");
    }
}

// ── Tiles geometry and the rename box (batch TILES) ─────────────────────

/// Records a mismatch instead of stopping, so one run lists every
/// measurement that is off.
macro_rules! check {
    ($bad:expr, $ok:expr, $($msg:tt)+) => {
        let ok: bool = $ok;
        if !ok {
            $bad.push(format!($($msg)+));
        }
    };
}

/// The bounds of every text line drawn under `scope`, top to bottom.
fn line_boxes(cx: &mut TestAppContext, fx: &Fixture, scope: &str) -> Vec<Bounds<Pixels>> {
    let want = gpui_kit::ElementId::from(SharedString::from(scope.to_string()));
    let mut lines: Vec<Bounds<Pixels>> = with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible() && t.path().contains(&want))
            .map(|t| t.bounds())
            .collect()
    });
    lines.sort_by(|a, b| a.top().partial_cmp(&b.top()).unwrap());
    lines
}

/// A tile size's CSS geometry (`tile-layout.ts:120-136`, `TileSurface.svelte:
/// 58-85`): `--tile-padding` top and bottom, the icon, the grid gap, and
/// from them the box (1px top edge, paddings, icon, 4px gap, 37px name
/// block, 3px underline), `rowHeight` (paddings, icon, 4, 37, 2, gap) and
/// where the name's first line starts (edge, top padding, icon, gap, the
/// name's 1px `padding-top`). Compact keeps three quarters of each spacing,
/// rounded (`Math.round`).
struct TileCss {
    size: &'static str,
    compact: bool,
    box_: f32,
    pitch: f32,
    name_top: f32,
}

fn tile_css(size: &'static str, compact: bool) -> TileCss {
    let (pad_top, pad_bottom, icon, gap): (f32, f32, f32, f32) = match size {
        "small" => (6., 6., 48., 2.),
        "medium" => (12., 10., 64., 6.),
        "large" => (12., 10., 96., 6.),
        _ => (12., 10., 128., 6.),
    };
    let space = |v: f32| if compact { (v * 0.75).round() } else { v };
    let (pad_top, pad_bottom, gap) = (space(pad_top), space(pad_bottom), space(gap));
    TileCss {
        size,
        compact,
        box_: 1. + pad_top + icon + 4. + 37. + pad_bottom + 1.,
        pitch: pad_top + icon + 4. + 37. + pad_bottom + 2. + gap,
        name_top: 1. + pad_top + icon + 4. + 1.,
    }
}

fn crest_tiles(cx: &mut TestAppContext, zoom: f64, css: &TileCss, (w, h): (f32, f32)) -> Fixture {
    let (size, compact) = (css.size, css.compact);
    let fx = fixture_with(
        cx,
        |root| {
            for i in 0..30 {
                fs::write(root.join(format!("hylian-crest-{i:02}.png")), "x").unwrap();
            }
        },
        (w, h),
        move |s| {
            s.zoom_level = zoom;
            s.view_mode = "tiles".into();
            s.thumbnail_size = size.into();
            s.compact = compact;
            s.folder_peek = false;
        },
    );
    // A folder of images opens in the Images view (#2493).
    run(cx, &fx, CommandId::ViewTiles);
    fx
}

/// PX-T1 (`TilesView.svelte:91` `viewportPadding="8px"`; `TileSurface.svelte:
/// 58-65` `.tile-item { padding: var(--tile-padding); border: 1px solid
/// transparent; border-bottom-width: 3px }`; `EntryNameLabel.svelte:77-90`
/// `.name-tiles { padding-top: 1px; line-height: 1.4 }` at 13px): the grid
/// starts 8px down the list; a tile's box is its CSS height (Small 105px,
/// Medium 131, Large 163) and rows step `rowHeight` (105, 135, 167); the
/// name's first line starts below the icon (Small 60px into the tile) and
/// the next 18.2px below it, at 67, 90, 100 and 140%. WebKit snaps each
/// edge to a whole pixel, so edges hold to a pixel at fractional zooms and
/// to half a pixel at 100% and 140%.
#[gpui_kit::test]
fn tiles_sit_where_the_webview_lays_out_their_box_and_name(cx: &mut TestAppContext) {
    let mut bad = Vec::new();
    for size in ["small", "medium", "large"] {
        let css = tile_css(size, false);
        for zoom in [67f64, 90., 100., 140.] {
            let z = zoom as f32 / 100.;
            let tol = if zoom == 100. || zoom == 140. {
                0.5
            } else {
                1.0
            };
            // The name block's parts round one by one inside the box.
            let name_tol = if tol == 0.5 { 1.0 } else { 1.5 };
            let tag = format!("{size} {zoom}%");
            let fx = crest_tiles(cx, zoom, &css, (1100., 900.));
            let list = list_box(cx, &fx);
            let first = entry(cx, &fx, "hylian-crest-00.png").expect("the first tile");
            check!(
                bad,
                near(first.top() - list.top(), px(8. * z), tol),
                "{tag}: the grid starts 8px down: {first:?} in {list:?}"
            );
            check!(
                bad,
                near(first.size.height, px(css.box_ * z), tol.max(0.75)),
                "{tag}: the box is {}px: {first:?}",
                css.box_
            );
            let below = (1..30)
                .map(|i| entry(cx, &fx, &format!("hylian-crest-{i:02}.png")).expect("a tile"))
                .find(|b| b.top() > first.top())
                .expect("a second row");
            check!(
                bad,
                near(below.top() - first.top(), px(css.pitch * z), tol),
                "{tag}: rows step {}px: {first:?} then {below:?}",
                css.pitch
            );
            let path = s(&fx.root.join("hylian-crest-00.png"));
            let lines = line_boxes(cx, &fx, &format!("tile-name-{path}"));
            assert!(!lines.is_empty(), "{tag}: the name is drawn");
            let line = 18.2 * z;
            // A line's text is centred in its 18.2px box.
            let first_box_top = lines[0].center().y - px(line / 2.);
            check!(
                bad,
                near(first_box_top - first.top(), px(css.name_top * z), name_tol),
                "{tag}: the name starts {}px into its tile: {lines:?} in {first:?}",
                css.name_top
            );
            if let [a, b, ..] = lines.as_slice() {
                check!(
                    bad,
                    near(b.top() - a.top(), px(line), 0.3),
                    "{tag}: the name's lines are 18.2px apart: {lines:?}"
                );
            }
            // PIX-2(s): the name spans the tile less its side padding
            // (unrounded) and 1px borders floored to the device grid, so
            // `photo-11.png` wraps where WebKit wraps it.
            let name = find(cx, &fx, format!("tile-name-{path}")).expect("the name block");
            let pad_x = if size == "small" { 4. } else { 8. };
            let inset = pad_x * z + z.floor().max(1.);
            check!(
                bad,
                // Boxes snap to half pixels; a rounded inset missed by 1.4-1.6.
                near(first.size.width - name.size.width, px(2. * inset), 0.75),
                "{tag}: the name is {inset}px in from each side: {name:?} in {first:?}"
            );
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// TILES review: a tile's box never runs past its row, at any zoom, size or
/// density. `.virtual-item` rows (`VirtualList.svelte:250-253`, `:286-291`)
/// sit `rowHeight` apart and clip their tile; WebKit snaps every edge to a
/// whole pixel, so a Small box, as tall as its row, ends exactly where the
/// next row starts, and a selected tile's fill never laps onto the next
/// row. A box rounded on its own ran 0.25 to 0.35px past it (Small 125%,
/// 67%, compact Small 110%).
#[gpui_kit::test]
fn tile_boxes_never_run_past_their_row(cx: &mut TestAppContext) {
    let mut bad = Vec::new();
    for compact in [false, true] {
        for size in ["small", "medium", "large", "xlarge"] {
            let css = tile_css(size, compact);
            for zoom in [50f64, 67., 90., 110., 125., 133., 150., 200.] {
                let tag = format!("{size}{} {zoom}%", if compact { " compact" } else { "" });
                let fx = crest_tiles(cx, zoom, &css, (900., 700.));
                select_name(cx, &fx, "hylian-crest-00.png");
                let mut tiles: Vec<Bounds<Pixels>> = (0..30)
                    .filter_map(|i| entry(cx, &fx, &format!("hylian-crest-{i:02}.png")))
                    .collect();
                tiles.sort_by(|a, b| {
                    (a.left(), a.top())
                        .partial_cmp(&(b.left(), b.top()))
                        .unwrap()
                });
                let mut pairs = 0;
                for w in tiles.windows(2) {
                    let (a, b) = (w[0], w[1]);
                    if (a.left() - b.left()).abs() > px(0.5) {
                        continue;
                    }
                    pairs += 1;
                    check!(
                        bad,
                        a.bottom() <= b.top(),
                        "{tag}: {a:?} runs past its row into {b:?}"
                    );
                    if css.box_ == css.pitch {
                        check!(
                            bad,
                            a.bottom() == b.top(),
                            "{tag}: a box as tall as its row ends on the next: {a:?} {b:?}"
                        );
                    }
                }
                assert!(pairs > 0, "{tag}: two rows drawn");
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// TILES review: the plain grid and the peek layout place a row by one
/// rule, `round((8 + r * rowHeight) * zoom)` (WebKit's snapped
/// `.virtual-item` top under the 8px viewport padding): row 20 sits there
/// in the grid, and stays there when a panel opens below it. Rows the grid
/// stepped by a rounded pitch drifted 0.5px a row from the peek layout at
/// 50% (10px by row 20), so opening a panel moved them.
#[gpui_kit::test]
fn the_grid_and_the_peek_layout_place_row_20_alike(cx: &mut TestAppContext) {
    for zoom in [50f64, 133.] {
        let z = zoom as f32 / 100.;
        let fx = fixture_with(
            cx,
            |root| {
                for i in 0..300 {
                    fs::create_dir(root.join(format!("d{i:03}"))).unwrap();
                }
            },
            (600., 4800.),
            move |s| {
                s.zoom_level = zoom;
                s.view_mode = "tiles".into();
                s.folder_peek = true;
            },
        );
        let d = |i: usize| fx.root.join(format!("d{i:03}"));
        let top_of = |cx: &mut TestAppContext, i: usize| {
            entry(cx, &fx, &format!("d{i:03}")).map(|b| b.top())
        };
        let first = top_of(cx, 0).expect("row 0");
        let columns = (0..50)
            .take_while(|&i| top_of(cx, i) == Some(first))
            .count();
        let row20 = 20 * columns;
        assert!(
            23 * columns < 300,
            "{zoom}%: {columns} columns leave rows past 22"
        );
        let list = list_box(cx, &fx);
        let grid = top_of(cx, row20).expect("row 20 drawn");
        let want = ((8. + 20. * 105.) * z).round();
        assert!(
            near(grid - list.top(), px(want), 0.01),
            "{zoom}%: row 20 at {:?}, want {want}",
            grid - list.top()
        );
        // A panel on row 22's first folder opens below that row.
        let path = s(&d(22 * columns));
        fx.ws.update(cx, |ws, cx| {
            ws.active_pane()
                .update(cx, |p, cx| p.toggle_peek(&path, cx))
        });
        settle(cx, &fx);
        assert!(
            find(cx, &fx, "tile-panels").is_some(),
            "{zoom}%: the peek layout draws"
        );
        let peek = top_of(cx, row20).expect("row 20 drawn");
        assert_eq!(peek, grid, "{zoom}%: row 20 stays where the grid put it");
    }
}

/// PX-T1, PX2-N1, PX2-N2 (`EntryName.svelte:294-307` `.rename-input {
/// padding: 2px 6px; border: 1px solid accent; border-radius:
/// var(--radius-sm); box-shadow: 0 0 0 1px accent }`, `+page.svelte:399`
/// `--radius-sm: 8px`; `:346-366` `.tile-rename { line-height: 1.4 }` at
/// 13px; `:151-198` `autoSizeRename` sets the height to `scrollHeight + 2`):
/// the Tiles rename box's rows are 18.2px apart; it is 24px tall for one
/// row and 42px (90%, 100%) or 43px (140%, WebKit's zoomed `scrollHeight`
/// rounds up) for two; its corners are 8px; its ring is 1px outside it;
/// its rows sit inside its edge. Small and Medium tiles. Below 100% the
/// shell's edge and padding round up (1 and 2px at 90%, for 0.9 and 1.8),
/// so the box may be up to 1.5px taller than WebKit's to hold its rows.
#[gpui_kit::test]
fn the_tiles_rename_box_has_the_webviews_height_ring_and_pitch(cx: &mut TestAppContext) {
    let mut bad = Vec::new();
    for size in ["small", "medium"] {
        for (zoom, one, two) in [(90f64, 24f32, 42f32), (100., 24., 42.), (140., 24., 43.)] {
            let z = zoom as f32 / 100.;
            let (lo, hi) = if zoom < 100. { (0.5, 1.5) } else { (0.5, 0.5) };
            let tall = |b: Bounds<Pixels>, want: f32| {
                let h = f32::from(b.size.height);
                h >= want * z - lo && h <= want * z + hi
            };
            let fx = crest_fixture_sized(cx, zoom, size);
            let zoom = format!("{size} {zoom}");
            run(cx, &fx, CommandId::ViewTiles);
            select_name(cx, &fx, "hylian-crest.png");
            keys(cx, &fx, "f2");
            let p = pane(cx, &fx);
            keys(cx, &fx, &common::field_chord("ctrl-a"));
            type_text(cx, &fx, "crest");
            assert_eq!(edit_lines(cx, &p).len(), 1, "{zoom}%: one row");
            let box_ = find(cx, &fx, "rename-editor").expect("the box");
            check!(
                bad,
                tall(box_, one),
                "{zoom}%: one row is {one}px tall: {box_:?}"
            );

            let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
            let scaled = |v: Pixels| f32::from(v) * scale;
            let frame = quads
                .iter()
                .rev()
                .find(|q| {
                    (q.bounds.origin.x.0 - scaled(box_.left())).abs() < 1.0
                        && (q.bounds.origin.y.0 - scaled(box_.top())).abs() < 1.0
                        && (q.bounds.size.width.0 - scaled(box_.size.width)).abs() < 1.0
                        && q.border_widths.top.0 > 0.0
                })
                .expect("the box's bordered frame");
            check!(
                bad,
                (frame.corner_radii.top_left.0 - 8. * z * scale).abs() < 0.75,
                "{zoom}%: the corners are 8px, not {}",
                frame.corner_radii.top_left.0 / scale / z
            );
            let shadows = with_window(cx, &fx, |w, _| w.painted_shadows());
            let ring = shadows
                .iter()
                .filter(|sh| sh.blur_radius.0 == 0.0)
                .find(|sh| {
                    let b = sh.shape_bounds;
                    b.origin.x.0 <= scaled(box_.left())
                        && b.origin.y.0 <= scaled(box_.top())
                        && (b.origin.x.0 - scaled(box_.left())).abs() < 4.0 * z * scale
                        && (b.origin.y.0 - scaled(box_.top())).abs() < 4.0 * z * scale
                })
                .expect("the box's ring");
            // The ring paints whole device pixels outward (`cover_bounds`):
            // CSS's 1px ring is 1.4 device px at 140%, which covers 2.
            let outset = scaled(box_.left()) - ring.shape_bounds.origin.x.0;
            check!(
                bad,
                near(px(outset), px((z * scale).ceil()), 0.01),
                "{zoom}%: the ring sits {} device px outside the box, not {outset}",
                (z * scale).ceil()
            );

            type_text(cx, &fx, " of the hyrule royal family");
            let rows = edit_lines(cx, &p);
            assert_eq!(rows.len(), 2, "{zoom}%: two rows: {rows:?}");
            let box_ = find(cx, &fx, "rename-editor").expect("the box");
            check!(
                bad,
                tall(box_, two),
                "{zoom}%: two rows are {two}px tall: {box_:?}"
            );
            let first = p
                .read_with(cx, |p, cx| p.edit_range_bounds(0..1, cx))
                .expect("laid out");
            let second = p
                .read_with(cx, |p, cx| {
                    p.edit_range_bounds(rows[0].len()..rows[0].len() + 1, cx)
                })
                .expect("laid out");
            check!(
                bad,
                near(second.top() - first.top(), px(18.2 * z), 0.25),
                "{zoom}%: rows are 18.2px apart: {first:?} then {second:?}"
            );
            // Both rows inside the box's 1px edge (drawn whole).
            let edge = px(z.round().max(1.0));
            check!(
                bad,
                first.top() >= box_.top() + edge && second.bottom() <= box_.bottom() - edge,
                "{zoom}%: the rows {first:?} {second:?} sit inside the edge of {box_:?}"
            );
            keys(cx, &fx, "escape");
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// TXT-R2: the Tiles box is the WebView's `<textarea>`, whose 1px edge and
/// 2px 6px padding are its own: a press there places the caret at the
/// nearest place in the text (the start of the row beside a left-padding
/// press, the glyph under a top- or bottom-padding press, the end of the
/// row beside a right-padding press), at both zooms. The Details and List
/// box (`<input>`, the same padding) does the same.
#[gpui_kit::test]
fn a_press_in_the_rename_boxs_padding_places_the_caret(cx: &mut TestAppContext) {
    for zoom in [100f64, 150.] {
        let fx = crest_fixture(cx, zoom);
        let z = zoom as f32 / 100.;
        run(cx, &fx, CommandId::ViewTiles);
        select_name(cx, &fx, "hylian-crest.png");
        keys(cx, &fx, "f2");
        let p = pane(cx, &fx);
        keys(cx, &fx, &common::field_chord("ctrl-a"));
        let text = "summer holiday photos from the old lake house.png";
        type_text(cx, &fx, text);
        let lines = edit_lines(cx, &p);
        assert!(lines.len() >= 2, "it wraps: {lines:?}");
        let box_ = find(cx, &fx, "rename-editor").expect("the box");
        let glyph = |cx: &mut TestAppContext, at: usize| {
            p.read_with(cx, |p, cx| p.edit_range_bounds(at..at + 1, cx))
                .expect("laid out")
        };
        let caret = |cx: &mut TestAppContext| p.read_with(cx, |p, cx| p.edit_selection(cx));
        let row2 = lines[0].len();
        let (first_row, second_row) = (glyph(cx, 0).center().y, glyph(cx, row2).center().y);
        // The left padding beside the second row: that row's start.
        click(cx, &fx, point(box_.left() + px(4. * z), second_row));
        assert_eq!(caret(cx), Some(row2..row2), "{zoom}%: left padding");
        // The top padding over a glyph of the first row: before it.
        let g = glyph(cx, 3);
        click(
            cx,
            &fx,
            point(g.left() + g.size.width / 4., box_.top() + px(2. * z)),
        );
        assert_eq!(caret(cx), Some(3..3), "{zoom}%: top padding");
        // The right padding beside the last row: its end.
        let last_row = glyph(cx, text.len() - 1).center().y;
        click(cx, &fx, point(box_.right() - px(4. * z), last_row));
        assert_eq!(
            caret(cx),
            Some(text.len()..text.len()),
            "{zoom}%: right padding"
        );
        // The bottom padding under a glyph of the last row: before it.
        let at = text.len() - 2;
        let g = glyph(cx, at);
        click(
            cx,
            &fx,
            point(g.left() + g.size.width / 4., box_.bottom() - px(2. * z)),
        );
        assert_eq!(caret(cx), Some(at..at), "{zoom}%: bottom padding");
        // The edge itself is the box's too.
        click(cx, &fx, point(box_.left() + px(0.5 * z), first_row));
        assert_eq!(caret(cx), Some(0..0), "{zoom}%: the edge");
        assert_eq!(
            draft(cx, &p).as_deref(),
            Some(text),
            "{zoom}%: still editing"
        );
        keys(cx, &fx, "escape");

        // Details: the one-line box's padding is the field's too.
        run(cx, &fx, CommandId::ViewDetails);
        select_name(cx, &fx, "hylian-crest.png");
        keys(cx, &fx, "f2");
        let p = pane(cx, &fx);
        let box_ = find(cx, &fx, "rename-editor").expect("the box");
        click(cx, &fx, point(box_.left() + px(4. * z), box_.center().y));
        assert_eq!(caret(cx), Some(0..0), "{zoom}%: Details, left padding");
        let end = "hylian-crest.png".len();
        click(cx, &fx, point(box_.right() - px(3. * z), box_.center().y));
        assert_eq!(
            p.read_with(cx, |p, cx| p.edit_selection(cx)),
            Some(end..end),
            "{zoom}%: Details, right padding"
        );
        keys(cx, &fx, "escape");
    }
}

/// TILES review probes: at fractional zooms the Tiles box's rows sit on
/// the line pitch, so a press anywhere on a glyph of the last row (near its
/// top or its bottom) puts the caret before that glyph, and Up/Down move
/// between neighbouring rows and back to the same place.
#[gpui_kit::test]
fn a_tiles_rename_caret_follows_its_rows_at_fractional_zooms(cx: &mut TestAppContext) {
    for zoom in [90f64, 125., 133.] {
        let fx = crest_fixture(cx, zoom);
        run(cx, &fx, CommandId::ViewTiles);
        select_name(cx, &fx, "hylian-crest.png");
        keys(cx, &fx, "f2");
        let p = pane(cx, &fx);
        keys(cx, &fx, &common::field_chord("ctrl-a"));
        let text = "summer holiday photos from the old lake house by the quiet northern shore.png";
        type_text(cx, &fx, text);
        let lines = edit_lines(cx, &p);
        assert!(lines.len() >= 4, "{zoom}%: four rows: {lines:?}");
        let starts: Vec<usize> = lines
            .iter()
            .scan(0, |at, l| {
                let s = *at;
                *at += l.len();
                Some(s)
            })
            .collect();
        let row_of = |at: usize| starts.iter().rposition(|&s| s <= at).unwrap();
        let glyph = |cx: &mut TestAppContext, at: usize| {
            p.read_with(cx, |p, cx| p.edit_range_bounds(at..at + 1, cx))
                .expect("laid out")
        };
        let caret = |cx: &mut TestAppContext| p.read_with(cx, |p, cx| p.edit_selection(cx));
        let last = lines.len() - 1;
        let box_ = find(cx, &fx, "rename-editor").expect("the box");
        // Every glyph of the last row, its last one included (`TILES-R3`:
        // upstream's `closest_index_for_x` put any press past the start of
        // a line's last glyph at the line's end).
        for at in starts[last]..text.len() {
            let g = glyph(cx, at);
            let edge = px((zoom as f32 / 100.).round().max(1.));
            assert!(
                g.bottom() <= box_.bottom() - edge + px(0.01),
                "{zoom}%: glyph {at}'s row inside the box's edge: {g:?} in {box_:?}"
            );
            for y in [g.top() + px(1.), g.bottom() - px(1.)] {
                click(cx, &fx, point(g.left() + g.size.width / 4., y));
                assert_eq!(
                    caret(cx),
                    Some(at..at),
                    "{zoom}%: a press at {y:?} on {g:?} (last row)"
                );
            }
        }
        // Up from the middle of the last row lands on the row above; Down
        // comes back to the same place, row by row.
        let mid = starts[last] + lines[last].len() / 2;
        let g = glyph(cx, mid);
        click(cx, &fx, point(g.left() + g.size.width / 4., g.center().y));
        assert_eq!(caret(cx), Some(mid..mid), "{zoom}%: set up");
        let mut path = vec![mid];
        for row in (0..last).rev() {
            keys(cx, &fx, "up");
            let at = caret(cx).expect("editing").start;
            assert_eq!(row_of(at), row, "{zoom}%: up from {path:?} to {at}");
            path.push(at);
        }
        path.pop();
        for (row, want) in (1..=last).zip(path.iter().rev()) {
            keys(cx, &fx, "down");
            let at = caret(cx).expect("editing").start;
            assert_eq!(row_of(at), row, "{zoom}%: down to row {row}: {at}");
            assert_eq!(at, *want, "{zoom}%: down retraces up");
        }
        assert_eq!(
            draft(cx, &p).as_deref(),
            Some(text),
            "{zoom}%: still editing"
        );
        keys(cx, &fx, "escape");
    }
}

/// A:181: a rename kept across a switch into Tiles changes to the wrapping
/// box with its draft and the keyboard, and back again.
#[gpui_kit::test]
fn a_rename_switching_into_tiles_keeps_its_draft(cx: &mut TestAppContext) {
    let fx = fixture(cx, 5, (1100., 700.), |_| {});
    select_name(cx, &fx, &name(1));
    keys(cx, &fx, "f2");
    type_text(cx, &fx, "kept-draft");
    let p = pane(cx, &fx);
    // The box keeps every window command for itself (#1960): the view
    // changes under it from elsewhere (the View menu's mouse path).
    let view = |cx: &mut TestAppContext, id| {
        let p = p.clone();
        cx.update_window(fx.handle, |_, w, cx| p.update(cx, |p, cx| p.run(id, w, cx)))
            .unwrap();
        settle(cx, &fx);
    };
    view(cx, CommandId::ViewTiles);
    assert_eq!(draft(cx, &p).as_deref(), Some("kept-draft.md"));
    assert!(editor_focused(cx, &fx, &p), "the keyboard stays");
    let anchor = find(cx, &fx, "rename-anchor").unwrap();
    let editor = find(cx, &fx, "rename-editor").unwrap();
    assert!(
        near(editor.center().x, anchor.center().x, 1.0),
        "the Tiles box: {editor:?} {anchor:?}"
    );
    view(cx, CommandId::ViewDetails);
    assert_eq!(draft(cx, &p).as_deref(), Some("kept-draft.md"));
    assert!(editor_focused(cx, &fx, &p));
    keys(cx, &fx, "enter");
    assert!(fx.root.join("kept-draft.md").exists());
}

/// `name`'s entry inside pane `pane` (several panes may list it).
fn scoped_entry(
    cx: &mut TestAppContext,
    fx: &Fixture,
    pane: impl std::fmt::Display,
    name: &str,
) -> Option<Bounds<Pixels>> {
    let scope = SharedString::from(format!("pane-{pane}"));
    let id = entry_id(fx, name);
    with_window(cx, fx, move |w, _| {
        w.within(scope).try_find(id).map(|e| e.bounds())
    })
}

/// Every pane of the active tab, in layout order.
fn panes(cx: &mut TestAppContext, fx: &Fixture) -> Vec<Entity<PaneView>> {
    fx.ws.read_with(cx, |ws, _| {
        ws.workspace()
            .active_tab()
            .panes()
            .into_iter()
            .filter_map(|id| ws.pane(id).cloned())
            .collect()
    })
}

/// Tab across split panes makes the pane it reaches the active one
/// (`ExplorerPane.svelte`'s `onfocusincapture` → `setActivePane`), so the
/// arrows, F2 and New Folder all act on the pane the keyboard is in.
#[gpui_kit::test]
fn tab_into_the_other_split_pane_makes_it_the_active_one(cx: &mut TestAppContext) {
    use explorer_gpui::model::pane::InlineEdit;
    // With the address bar, Tab reaches the other pane's bar first;
    // without it, its separators or its list.
    for (view, address_bar) in [
        (CommandId::ViewDetails, true),
        (CommandId::ViewList, true),
        (CommandId::ViewTiles, true),
        (CommandId::ViewDetails, false),
        (CommandId::ViewList, false),
        (CommandId::ViewTiles, false),
    ] {
        let fx = fixture(cx, 5, (1300., 700.), |s| s.show_address_bar = address_bar);
        run(cx, &fx, view);
        keys(cx, &fx, "ctrl-shift-d");
        let both = panes(cx, &fx);
        assert_eq!(both.len(), 2, "{view:?}: split");
        let root = s(&fx.root);
        for p in &both {
            p.update(cx, |p, cx| p.navigate(&root, cx));
        }
        settle(cx, &fx);
        let (left, right) = (both[0].clone(), both[1].clone());
        let right_id = right.read_with(cx, |p, _| p.id);
        let at = scoped_entry(cx, &fx, right_id, &name(0))
            .expect("in the right pane")
            .center();
        click(cx, &fx, at);
        keys(cx, &fx, "end");
        let right_cursor = right.read_with(cx, |p, _| p.state.cursor());
        let active = |cx: &mut TestAppContext| {
            fx.ws
                .read_with(cx, |ws, _| ws.active_pane())
                .read_with(cx, |p, _| p.id)
        };
        assert_eq!(active(cx), right_id);
        let in_pane = |cx: &mut TestAppContext, p: &Entity<PaneView>| {
            let p = p.clone();
            with_window(cx, &fx, move |w, cx| p.read(cx).holds_focus(w, cx))
        };
        let on_list = |cx: &mut TestAppContext, p: &Entity<PaneView>| {
            let p = p.clone();
            with_window(cx, &fx, move |w, cx| {
                p.read(cx).focus_handle_ref().is_focused(w)
            })
        };
        let mut reached = false;
        for step in 0..60 {
            keys(cx, &fx, "tab");
            for p in [&left, &right] {
                if in_pane(cx, p) {
                    let id = p.read_with(cx, |p, _| p.id);
                    assert_eq!(
                        active(cx),
                        id,
                        "{view:?}, Tab {step}: the pane the keyboard is in is active"
                    );
                }
            }
            if on_list(cx, &left) {
                reached = true;
                break;
            }
        }
        assert!(reached, "{view:?}: Tab reaches the left list");

        keys(cx, &fx, "down");
        assert!(
            left.read_with(cx, |p, _| p.state.cursor()).is_some(),
            "{view:?}: the arrows move the left cursor"
        );
        assert_eq!(right.read_with(cx, |p, _| p.state.cursor()), right_cursor);
        keys(cx, &fx, "ctrl-shift-n");
        assert!(
            matches!(
                left.read_with(cx, |p, _| p.state.edit.clone()),
                Some(InlineEdit::Create { .. })
            ),
            "{view:?}: New Folder names in the left pane"
        );
        assert!(right.read_with(cx, |p, _| p.state.edit.is_none()));
        keys(cx, &fx, "escape");
        keys(cx, &fx, "f2");
        assert!(draft(cx, &left).is_some(), "{view:?}: F2 renames there");
        assert!(draft(cx, &right).is_none());
        keys(cx, &fx, "escape");
    }
}

/// `rename-per-pane.spec` (#1960): both split panes on one folder; F2
/// opens the editor only in the pane that asked, and the typed name
/// commits there.
#[gpui_kit::test]
fn f2_renames_in_the_split_pane_that_asked(cx: &mut TestAppContext) {
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        let fx = fixture(cx, 5, (1300., 700.), |_| {});
        run(cx, &fx, view);
        keys(cx, &fx, "ctrl-shift-d");
        let both = panes(cx, &fx);
        assert_eq!(both.len(), 2, "{view:?}: split");
        let root = s(&fx.root);
        for p in &both {
            p.update(cx, |p, cx| p.navigate(&root, cx));
        }
        settle(cx, &fx);
        // The left pane takes the press and F2.
        let left = both[0].read_with(cx, |p, _| p.id);
        let center = scoped_entry(cx, &fx, left, &name(2))
            .expect("in the left pane")
            .center();
        click(cx, &fx, center);
        keys(cx, &fx, "f2");
        assert!(
            draft(cx, &both[0]).is_some(),
            "{view:?}: the left pane edits"
        );
        assert!(
            draft(cx, &both[1]).is_none(),
            "{view:?}: only the left pane"
        );
        assert!(editor_focused(cx, &fx, &both[0]));
        type_text(cx, &fx, "meeting-notes");
        keys(cx, &fx, "enter");
        assert!(fx.root.join("meeting-notes.md").exists(), "{view:?}");
        assert!(!fx.root.join(name(2)).exists());
        assert!(draft(cx, &both[0]).is_none() && draft(cx, &both[1]).is_none());
    }
}

/// Opens `name`'s rename and types `draft-name` over its stem.
fn start_draft(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> Entity<PaneView> {
    select_name(cx, fx, name);
    keys(cx, fx, "f2");
    type_text(cx, fx, "draft-name");
    let p = pane(cx, fx);
    assert_eq!(draft(cx, &p).as_deref(), Some("draft-name.md"));
    assert!(editor_focused(cx, fx, &p));
    p
}

/// "scrolling the renaming row far away and back keeps the edit", for
/// Details, the List flow, classic List, Tiles with Folder Peek and classic
/// Tiles: the box keeps its draft and the keyboard while its row is out of
/// the drawn window, and nothing commits or cancels behind the user's back.
#[gpui_kit::test]
fn scrolling_the_renaming_row_away_and_back_keeps_the_edit(cx: &mut TestAppContext) {
    for (label, view, peek) in [
        ("details", CommandId::ViewDetails, true),
        ("list", CommandId::ViewList, true),
        ("list-classic", CommandId::ViewList, false),
        ("tiles", CommandId::ViewTiles, true),
        ("tiles-classic", CommandId::ViewTiles, false),
    ] {
        let fx = fixture(cx, 800, (1100., 700.), |s| s.folder_peek = peek);
        run(cx, &fx, view);
        let p = start_draft(cx, &fx, &name(0));
        // Far away: the end of the folder shows, not its start.
        for _ in 0..60 {
            if entry(cx, &fx, &name(799)).is_some() {
                break;
            }
            wheel_px(cx, &fx, 0., 3000.);
        }
        assert!(entry(cx, &fx, &name(799)).is_some(), "{label}: at the end");
        assert!(
            entry(cx, &fx, &name(50)).is_none(),
            "{label}: the start is not drawn"
        );
        assert!(editor_focused(cx, &fx, &p), "{label}: still editing");
        type_text(cx, &fx, "-x");
        for _ in 0..60 {
            if entry(cx, &fx, &name(1)).is_some() {
                break;
            }
            wheel_px(cx, &fx, 0., -3000.);
        }
        assert!(
            entry(cx, &fx, &name(1)).is_some(),
            "{label}: back at the start"
        );
        assert_eq!(draft(cx, &p).as_deref(), Some("draft-name-x.md"), "{label}");
        assert!(editor_focused(cx, &fx, &p), "{label}");
        assert!(fx.root.join(name(0)).exists(), "{label}: nothing committed");
        assert!(!fx.root.join("draft-name-x.md").exists(), "{label}");
    }
}

/// A new entry's box keeps its draft and the keyboard while its row, the
/// list's first, is scrolled out of the drawn window, in every view; back
/// in view it fills its row again and Enter creates the entry.
#[gpui_kit::test]
fn scrolling_the_create_row_away_and_back_keeps_the_edit(cx: &mut TestAppContext) {
    for (label, view, peek) in [
        ("details", CommandId::ViewDetails, true),
        ("list", CommandId::ViewList, true),
        ("list-classic", CommandId::ViewList, false),
        ("tiles", CommandId::ViewTiles, true),
    ] {
        let fx = fixture(cx, 800, (1100., 700.), |s| s.folder_peek = peek);
        run(cx, &fx, view);
        keys(cx, &fx, "ctrl-shift-n");
        let p = pane(cx, &fx);
        let opened = find(cx, &fx, "new-folder-input").expect("the box");
        type_text(cx, &fx, "made");
        for _ in 0..60 {
            if entry(cx, &fx, &name(799)).is_some() {
                break;
            }
            wheel_px(cx, &fx, 0., 3000.);
        }
        assert!(
            find(cx, &fx, "create-row").is_none(),
            "{label}: its row is not drawn"
        );
        assert!(editor_focused(cx, &fx, &p), "{label}: still editing");
        type_text(cx, &fx, "-x");
        for _ in 0..60 {
            if find(cx, &fx, "create-row").is_some() {
                break;
            }
            wheel_px(cx, &fx, 0., -3000.);
        }
        assert_eq!(draft(cx, &p).as_deref(), Some("made-x"), "{label}");
        assert!(editor_focused(cx, &fx, &p), "{label}");
        let back = find(cx, &fx, "new-folder-input").expect("the box");
        assert_eq!(back, opened, "{label}: back in its place");
        keys(cx, &fx, "enter");
        assert!(fx.root.join("made-x").is_dir(), "{label}: created");
    }
}

/// "switching view mode mid-rename resumes the same edit": the draft and
/// the keyboard carry into List; Escape then cancels.
#[gpui_kit::test]
fn switching_the_view_mid_rename_resumes_the_edit(cx: &mut TestAppContext) {
    let fx = fixture(cx, 5, (1100., 700.), |_| {});
    let p = start_draft(cx, &fx, &name(1));
    cx.update_window(fx.handle, |_, w, cx| {
        p.update(cx, |p, cx| p.run(CommandId::ViewList, w, cx))
    })
    .unwrap();
    settle(cx, &fx);
    assert!(find(cx, &fx, "list-flow").is_some(), "List shows");
    assert_eq!(draft(cx, &p).as_deref(), Some("draft-name.md"));
    assert!(editor_focused(cx, &fx, &p));
    assert!(find(cx, &fx, "rename-editor").is_some(), "the box is drawn");
    keys(cx, &fx, "escape");
    assert!(draft(cx, &p).is_none());
    assert!(fx.root.join(name(1)).exists());
}

/// "a retained tab on the same folder never cancels the visible rename":
/// another tab on the folder, a press inside the box, and Enter commits.
#[gpui_kit::test]
fn another_tab_on_the_folder_never_cancels_the_rename(cx: &mut TestAppContext) {
    let fx = fixture(cx, 5, (1100., 700.), |_| {});
    keys(cx, &fx, "ctrl-t");
    let root = s(&fx.root);
    let p = pane(cx, &fx);
    p.update(cx, |p, cx| p.navigate(&root, cx));
    settle(cx, &fx);
    keys(cx, &fx, "ctrl-shift-tab");
    let p = start_draft(cx, &fx, &name(1));
    let editor = find(cx, &fx, "rename-editor").unwrap();
    click(cx, &fx, editor.center());
    assert_eq!(draft(cx, &p).as_deref(), Some("draft-name.md"));
    keys(cx, &fx, "enter");
    assert!(fx.root.join("draft-name.md").exists());
}

// ── Inline mutation lifetime (`inline-mutation-lifetime.spec`) ─────────────

/// A rename that fails on disk (the name is taken) keeps the editor open,
/// focused and marked, and a retry is typed straight into it; Escape
/// closes it. In every view.
#[gpui_kit::test]
fn a_failed_rename_keeps_the_editor_usable(cx: &mut TestAppContext) {
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        let fx = fixture(cx, 5, (1100., 700.), |_| {});
        fs::create_dir(fx.root.join("taken.md")).unwrap();
        keys(cx, &fx, "f5");
        run(cx, &fx, view);
        select_name(cx, &fx, &name(1));
        keys(cx, &fx, "f2");
        type_text(cx, &fx, "taken");
        keys(cx, &fx, "enter");
        let p = pane(cx, &fx);
        let error = p.read_with(cx, |p, _| {
            p.state
                .edit
                .as_ref()
                .and_then(|e| e.error().map(str::to_string))
        });
        assert!(error.is_some(), "{view:?}: the failure shows on the box");
        assert!(editor_focused(cx, &fx, &p), "{view:?}: still focused");
        keys(cx, &fx, &common::field_chord("ctrl-a"));
        type_text(cx, &fx, "retry.md");
        assert_eq!(draft(cx, &p).as_deref(), Some("retry.md"), "{view:?}");
        keys(cx, &fx, "enter");
        assert!(
            fx.root.join("retry.md").exists(),
            "{view:?}: the retry commits"
        );
        assert!(draft(cx, &p).is_none());
    }
}

/// "an old failure cannot disable or overwrite a reopened editor": the
/// first editor's rename fails after it was closed and the same row's
/// rename reopened; the new editor keeps its text, focus and no error.
#[gpui_kit::test]
fn an_old_failure_never_reaches_a_reopened_editor(cx: &mut TestAppContext) {
    let fx = fixture(cx, 5, (1100., 700.), |_| {});
    fs::create_dir(fx.root.join("taken.md")).unwrap();
    keys(cx, &fx, "f5");
    select_name(cx, &fx, &name(1));
    keys(cx, &fx, "f2");
    type_text(cx, &fx, "taken");
    // Enter, Escape and F2 again in one burst: the failure lands after.
    cx.simulate_keystrokes(fx.handle, "enter escape f2");
    let p = pane(cx, &fx);
    type_text(cx, &fx, "new-session");
    settle(cx, &fx);
    assert_eq!(draft(cx, &p).as_deref(), Some("new-session.md"));
    let error = p.read_with(cx, |p, _| {
        p.state
            .edit
            .as_ref()
            .and_then(|e| e.error().map(str::to_string))
    });
    assert_eq!(error, None, "the old failure is not this editor's");
    assert!(editor_focused(cx, &fx, &p));
    keys(cx, &fx, "escape");
    assert!(draft(cx, &p).is_none());
    assert!(fx.root.join(name(1)).exists());
}

/// "successful rename teardown stays single-owned": Enter commits and
/// closes the box; a second rename committed by a press on another row
/// commits it and selects the pressed row's pane state cleanly.
#[gpui_kit::test]
fn a_rename_commits_on_enter_and_on_a_press_elsewhere(cx: &mut TestAppContext) {
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        let fx = fixture(cx, 5, (1100., 700.), |_| {});
        run(cx, &fx, view);
        let p = start_draft(cx, &fx, &name(1));
        keys(cx, &fx, "enter");
        assert!(fx.root.join("draft-name.md").exists(), "{view:?}");
        assert!(draft(cx, &p).is_none(), "{view:?}: closed");
        select_name(cx, &fx, "draft-name.md");
        keys(cx, &fx, "f2");
        keys(cx, &fx, &common::field_chord("ctrl-a"));
        type_text(cx, &fx, "click-away.md");
        select_name(cx, &fx, &name(3));
        assert!(
            fx.root.join("click-away.md").exists(),
            "{view:?}: committed"
        );
        assert!(!fx.root.join("draft-name.md").exists());
        assert!(draft(cx, &p).is_none(), "{view:?}: no editor left");
    }
}

// ── Empty-folder cues after a move (#678) ──────────────────────────────────

fn drawn(cx: &mut TestAppContext, fx: &Fixture, id: String) -> bool {
    find(cx, fx, id).is_some()
}

/// Whether `dir`'s icon draws faded (the empty-folder cue) or plain.
fn cue(cx: &mut TestAppContext, fx: &Fixture, dir: &str) -> Option<bool> {
    let p = s(&fx.root.join(dir));
    if drawn(cx, fx, format!("ghost-{p}")) {
        Some(true)
    } else if drawn(cx, fx, format!("icon-{p}")) {
        Some(false)
    } else {
        None
    }
}

/// `empty-folder-move.spec` and the native `empty-folder-move.spec`: a move
/// the app makes (here a partial one: one source is missing) lands the file
/// in the empty Archive, whose cue clears, while its source folder, now
/// empty, gains one; an untouched empty folder and a hidden-only folder
/// keep theirs; and showing hidden files clears the hidden-only folder's.
/// In Details, List and Tiles, with the listing showing the folders
/// unchanged (no watcher event: the app's own move invalidates the probe).
#[gpui_kit::test]
fn a_move_clears_the_destination_cue_and_marks_the_emptied_source(cx: &mut TestAppContext) {
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        let fx = fixture_with(
            cx,
            |root| {
                for d in ["Source", "Archive", "Hidden-only", "Untouched-empty"] {
                    fs::create_dir(root.join(d)).unwrap();
                }
                fs::write(root.join("Source/proof.txt"), "native move proof\n").unwrap();
                fs::write(root.join("Hidden-only/.secret"), "hidden").unwrap();
            },
            (1100., 700.),
            |s| s.show_hidden = false,
        );
        run(cx, &fx, view);
        assert_eq!(
            cue(cx, &fx, "Archive"),
            Some(true),
            "{view:?}: Archive empty"
        );
        assert_eq!(cue(cx, &fx, "Source"), Some(false), "{view:?}");
        assert_eq!(cue(cx, &fx, "Untouched-empty"), Some(true), "{view:?}");
        assert_eq!(cue(cx, &fx, "Hidden-only"), Some(true), "{view:?}");
        let p = pane(cx, &fx);
        let sources = vec![
            fx.root.join("Source/proof.txt"),
            fx.root.join("Source/missing.txt"),
        ];
        let dest = fx.root.join("Archive");
        cx.update_window(fx.handle, |_, w, cx| {
            p.update(cx, |p, cx| {
                p.transfer(
                    sources,
                    dest,
                    explorer_gpui::model::mutations::TransferMode::Move,
                    w,
                    cx,
                )
            })
        })
        .unwrap();
        settle(cx, &fx);
        assert_eq!(
            fs::read_to_string(fx.root.join("Archive/proof.txt")).unwrap(),
            "native move proof\n"
        );
        assert!(!fx.root.join("Source/proof.txt").exists());
        assert_eq!(
            cue(cx, &fx, "Archive"),
            Some(false),
            "{view:?}: Archive filled"
        );
        assert_eq!(
            cue(cx, &fx, "Source"),
            Some(true),
            "{view:?}: Source emptied"
        );
        assert_eq!(cue(cx, &fx, "Untouched-empty"), Some(true), "{view:?}");
        assert_eq!(cue(cx, &fx, "Hidden-only"), Some(true), "{view:?}");
        run(cx, &fx, CommandId::ToggleHidden);
        assert_eq!(cue(cx, &fx, "Hidden-only"), Some(false), "{view:?}: shown");
        run(cx, &fx, CommandId::ToggleHidden);
        assert_eq!(cue(cx, &fx, "Hidden-only"), Some(true), "{view:?}");
        // The other views agree at once.
        for other in [
            CommandId::ViewDetails,
            CommandId::ViewList,
            CommandId::ViewTiles,
        ] {
            run(cx, &fx, other);
            assert_eq!(
                cue(cx, &fx, "Archive"),
                Some(false),
                "{other:?} after {view:?}"
            );
            assert_eq!(
                cue(cx, &fx, "Source"),
                Some(true),
                "{other:?} after {view:?}"
            );
        }
    }
}

// ── View section, tile sizes and the option picker (RM-34, RM-16) ──────────

/// The labelled rows under `scope` (`popup-menu` or a submenu), with the
/// row index each label sits in.
fn menu_rows(cx: &mut TestAppContext, fx: &Fixture, scope: &str) -> Vec<(usize, String)> {
    let want = gpui_kit::ElementId::from(SharedString::from(scope.to_string()));
    with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible() && t.path().contains(&want))
            .filter_map(|t| {
                let ix = t.path().iter().rev().find_map(|id| match id {
                    gpui_kit::ElementId::NamedInteger(name, ix)
                        if name.as_ref() == "menu-row" || name.as_ref() == "submenu-row" =>
                    {
                        Some(*ix as usize)
                    }
                    _ => None,
                })?;
                Some((ix, t.text().to_string()))
            })
            .collect()
    })
}

/// The rows' labels under `scope`, without hints or the submenu arrow.
fn menu_labels(cx: &mut TestAppContext, fx: &Fixture, scope: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    menu_rows(cx, fx, scope)
        .into_iter()
        .filter(|(ix, _)| seen.insert(*ix))
        .map(|(_, l)| l)
        .collect()
}

/// Every text drawn under `scope` (section labels included).
fn scope_texts(cx: &mut TestAppContext, fx: &Fixture, scope: &str) -> Vec<String> {
    let want = gpui_kit::ElementId::from(SharedString::from(scope.to_string()));
    with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible() && t.path().contains(&want))
            .map(|t| t.text().to_string())
            .collect()
    })
}

fn row_of(cx: &mut TestAppContext, fx: &Fixture, scope: &str, label: &str) -> usize {
    menu_rows(cx, fx, scope)
        .into_iter()
        .find(|(_, l)| l == label)
        .unwrap_or_else(|| panic!("{label} in {scope}"))
        .0
}

/// The labels of `scope`'s rows that draw the check mark.
fn checked(cx: &mut TestAppContext, fx: &Fixture, scope: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let rows: Vec<_> = menu_rows(cx, fx, scope)
        .into_iter()
        .filter(|(ix, _)| seen.insert(*ix))
        .collect();
    rows.into_iter()
        .filter(|(ix, _)| {
            let id = gpui_kit::ElementId::NamedInteger("menu-check".into(), *ix as u64);
            let scope = SharedString::from(scope.to_string());
            with_window(cx, fx, |w, _| w.within(scope).try_find(id).is_some())
        })
        .map(|(_, l)| l)
        .collect()
}

fn background_menu(cx: &mut TestAppContext, fx: &Fixture) {
    let at = list_box(cx, fx);
    // Right of the few rows, so the background; high enough that the menu
    // opens below the pointer, not shifted up under it.
    let at = point(at.right() - px(30.), at.top() + px(150.));
    right_click_at(cx, fx, at);
    assert!(
        menu_labels(cx, fx, "popup-menu").contains(&"New folder".to_string()),
        "the background menu opened"
    );
}

fn right_click_at(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>) {
    with_window(cx, fx, |w, cx| {
        w.dispatch_event(
            gpui_kit::MouseDownEvent {
                button: gpui_kit::MouseButton::Right,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        w.dispatch_event(
            gpui_kit::MouseUpEvent {
                button: gpui_kit::MouseButton::Right,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    });
    settle(cx, fx);
}

fn hover_row(cx: &mut TestAppContext, fx: &Fixture, label: &str) {
    let ix = row_of(cx, fx, "popup-menu", label);
    with_window(cx, fx, |w, cx| w.within("popup-menu").hover(ix, cx));
    settle(cx, fx);
}

fn click_row(cx: &mut TestAppContext, fx: &Fixture, scope: &str, label: &str) {
    let ix = row_of(cx, fx, scope, label);
    let id: gpui_kit::ElementId = if scope == "popup-menu" {
        ix.into()
    } else {
        ("submenu-item", ix).into()
    };
    let scope = SharedString::from(scope.to_string());
    with_window(cx, fx, |w, cx| w.within(scope).click(id, cx));
    settle(cx, fx);
}

fn view(cx: &mut TestAppContext, fx: &Fixture) -> explorer_gpui::domain::navigation::ViewMode {
    pane(cx, fx).read_with(cx, |p, _| p.state.view)
}

fn folder_tile_size(
    cx: &mut TestAppContext,
    fx: &Fixture,
) -> explorer_gpui::domain::thumbnails::ThumbnailSize {
    pane(cx, fx).read_with(cx, |p, cx| p.wanted_tile_size(cx))
}

/// The tile width the pane lays out with (`TileLayout`).
fn tile_layout(
    cx: &mut TestAppContext,
    fx: &Fixture,
) -> explorer_gpui::domain::thumbnails::TileLayout {
    pane(cx, fx).read_with(cx, |p, _| p.state.tile_layout)
}

fn layout_at(
    cx: &mut TestAppContext,
    size: explorer_gpui::domain::thumbnails::ThumbnailSize,
) -> explorer_gpui::domain::thumbnails::TileLayout {
    cx.read(|cx| AppState::get(cx).settings.tile_layout_at(size))
}

fn folder_views_file(fx: &Fixture) -> serde_json::Value {
    serde_json::from_str(&fs::read_to_string(fx.config.join("folder-views.json")).unwrap()).unwrap()
}

/// `ContextMenu.svelte`'s View section with Folder Peek off: List opens a
/// Columns submenu (Auto, 1, 2, 3) and Tiles an Icon Size submenu; hovering
/// one row opens its submenu and closes the other's. Choosing a count sets
/// `listViewColumns`; choosing a size sizes this folder's tiles only
/// (`folder-views.json`) without switching view; choosing the row itself
/// switches view.
#[gpui_kit::test]
fn the_view_section_offers_list_columns_and_this_folders_icon_size(cx: &mut TestAppContext) {
    use explorer_gpui::domain::navigation::ViewMode;
    use explorer_gpui::domain::thumbnails::ThumbnailSize::*;
    let fx = fixture_with(
        cx,
        |root| {
            fs::create_dir(root.join("sub")).unwrap();
            fs::write(root.join("a.txt"), "x").unwrap();
        },
        (1100., 700.),
        |s| s.folder_peek = false,
    );
    background_menu(cx, &fx);
    let texts = scope_texts(cx, &fx, "popup-menu");
    let at = texts
        .iter()
        .position(|l| l == "VIEW")
        .expect("the View label");
    let rows = menu_labels(cx, &fx, "popup-menu");
    let details = rows.iter().position(|l| l == "Details").unwrap();
    assert_eq!(
        rows[details..details + 3],
        ["Details", "List", "Tiles"].map(String::from),
        "{rows:?}"
    );
    assert!(texts[at..].starts_with(&["VIEW".to_string()]));
    hover_row(cx, &fx, "List");
    assert_eq!(
        menu_labels(cx, &fx, "list-submenu"),
        ["COLUMNS", "Auto", "1", "2", "3"]
    );
    assert_eq!(checked(cx, &fx, "list-submenu"), ["Auto"]);
    hover_row(cx, &fx, "Tiles");
    assert!(
        menu_labels(cx, &fx, "list-submenu").is_empty(),
        "one submenu at a time"
    );
    assert_eq!(
        menu_labels(cx, &fx, "tiles-submenu"),
        ["ICON SIZE", "Small", "Medium", "Large", "Extra Large"]
    );
    assert_eq!(checked(cx, &fx, "tiles-submenu"), ["Small"]);
    hover_row(cx, &fx, "Show hidden files");
    assert!(
        menu_labels(cx, &fx, "tiles-submenu").is_empty(),
        "leaving the row closes its submenu"
    );
    hover_row(cx, &fx, "List");
    click_row(cx, &fx, "list-submenu", "2");
    assert!(
        menu_labels(cx, &fx, "popup-menu").is_empty(),
        "a choice closes the menu"
    );
    assert_eq!(
        cx.read(|cx| AppState::get(cx).settings.list_view_columns),
        2
    );
    assert_eq!(view(cx, &fx), ViewMode::Details, "a count leaves the view");

    background_menu(cx, &fx);
    hover_row(cx, &fx, "List");
    assert_eq!(checked(cx, &fx, "list-submenu"), ["2"]);
    hover_row(cx, &fx, "Tiles");
    click_row(cx, &fx, "tiles-submenu", "Large");
    assert_eq!(view(cx, &fx), ViewMode::Details, "a size leaves the view");
    assert_eq!(folder_tile_size(cx, &fx), Large);
    assert_eq!(
        folder_views_file(&fx),
        serde_json::json!({ s(&fx.root): { "thumbnailSize": "large" } }),
        "the WebView's file and format"
    );
    assert_eq!(
        cx.read(|cx| AppState::get(cx).settings.thumbnail_size()),
        Small,
        "the global size stays"
    );

    // Choosing the row itself switches view, at the folder's size.
    background_menu(cx, &fx);
    click_row(cx, &fx, "popup-menu", "Tiles");
    assert_eq!(view(cx, &fx), ViewMode::Tiles);
    assert_eq!(tile_layout(cx, &fx), layout_at(cx, Large));
    background_menu(cx, &fx);
    // (Before a submenu opens: its rows' check ids share the menu's scope.)
    assert_eq!(checked(cx, &fx, "popup-menu"), ["Tiles"]);
    hover_row(cx, &fx, "Tiles");
    assert_eq!(checked(cx, &fx, "tiles-submenu"), ["Large"]);
    keys(cx, &fx, "escape");

    // Another folder keeps the global size; coming back restores Large.
    run(cx, &fx, CommandId::SelectAll);
    let sub = entry(cx, &fx, "sub").expect("sub drawn");
    click(cx, &fx, sub.center());
    keys(cx, &fx, "enter");
    assert_eq!(
        pane(cx, &fx).read_with(cx, |p, _| p.state.path().to_string()),
        s(&fx.root.join("sub"))
    );
    assert_eq!(tile_layout(cx, &fx), layout_at(cx, Small));
    run(cx, &fx, CommandId::GoBack);
    assert_eq!(
        pane(cx, &fx).read_with(cx, |p, _| p.state.path().to_string()),
        s(&fx.root)
    );
    assert_eq!(tile_layout(cx, &fx), layout_at(cx, Large));

    // Folder Peek on: List is a plain choice, with no Columns submenu.
    cx.update(|cx| AppState::update_settings(cx, |s| s.folder_peek = true));
    settle(cx, &fx);
    background_menu(cx, &fx);
    hover_row(cx, &fx, "List");
    assert!(menu_labels(cx, &fx, "list-submenu").is_empty());
    click_row(cx, &fx, "popup-menu", "List");
    assert_eq!(view(cx, &fx), ViewMode::List);
}

/// `.submenu-wrapper`'s `mouseleave` (`ContextMenu.svelte`): the wrapper
/// holds the row and its submenu, so the pointer can cross from one to
/// the other and the submenu stays; leaving both, whether from the row or
/// from the submenu, closes it.
#[gpui_kit::test]
fn a_submenu_closes_when_the_pointer_leaves_it_and_its_row(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        |root| fs::write(root.join("a.txt"), "x").unwrap(),
        (1100., 700.),
        |s| s.folder_peek = false,
    );
    let move_to = |cx: &mut TestAppContext, at: Point<Pixels>| {
        mouse(
            cx,
            &fx,
            gpui_kit::MouseMoveEvent {
                position: at,
                pressed_button: None,
                modifiers: Modifiers::default(),
            }
            .to_platform_input(),
        );
    };
    let open = |cx: &mut TestAppContext| !menu_labels(cx, &fx, "list-submenu").is_empty();
    for from_submenu in [false, true] {
        background_menu(cx, &fx);
        hover_row(cx, &fx, "List");
        assert!(open(cx), "hovering the row opens its submenu");
        let menu = find(cx, &fx, "popup-menu").unwrap();
        let sub = find(cx, &fx, "list-submenu").unwrap();
        // Across the seam into the submenu: still open.
        move_to(cx, sub.center());
        assert!(open(cx), "the pointer crossed into the submenu");
        if !from_submenu {
            hover_row(cx, &fx, "List");
            assert!(open(cx), "and back onto its row");
        }
        let outside = point(menu.left().min(sub.left()) - px(40.), menu.top() + px(10.));
        move_to(cx, outside);
        assert!(
            !open(cx),
            "leaving the {} for outside the menu closes the submenu",
            if from_submenu { "submenu" } else { "row" }
        );
        keys(cx, &fx, "escape");
    }
}

/// `view.setTileSize` (`palette-icon-view.spec`): "Tile View: Set Size"
/// opens the option picker on the folder's size; a choice sizes the folder
/// and switches to Tiles. The picker filters by label, Escape and a press
/// outside close it unchanged.
#[gpui_kit::test]
fn tile_view_set_size_picks_a_size_and_switches_to_tiles(cx: &mut TestAppContext) {
    use explorer_gpui::domain::navigation::ViewMode;
    use explorer_gpui::domain::thumbnails::ThumbnailSize::*;
    let fx = fixture(cx, 3, (1100., 700.), |s| s.thumbnail_size = "large".into());
    let picker = |cx: &mut TestAppContext| fx.ws.read_with(cx, |ws, _| ws.option_picker());
    run(cx, &fx, CommandId::SetTileSize);
    let p = picker(cx).expect("the option picker opened");
    assert_eq!(
        p.read_with(cx, |p, _| p.labels()),
        ["Small", "Medium", "Large", "Extra Large"]
    );
    assert_eq!(
        p.read_with(cx, |p, _| p.selected_id()),
        Some("large".into())
    );
    let tags: Vec<String> = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible() && t.text() == "current")
            .map(|t| t.text().to_string())
            .collect()
    });
    assert_eq!(tags.len(), 1, "one option is tagged current");
    type_text(cx, &fx, "med");
    assert_eq!(p.read_with(cx, |p, _| p.labels()), ["Medium"]);
    keys(cx, &fx, "enter");
    assert!(picker(cx).is_none(), "a choice closes it");
    assert_eq!(view(cx, &fx), ViewMode::Tiles);
    assert_eq!(folder_tile_size(cx, &fx), Medium);
    assert_eq!(tile_layout(cx, &fx), layout_at(cx, Medium));

    run(cx, &fx, CommandId::ViewDetails);
    run(cx, &fx, CommandId::SetTileSize);
    let p = picker(cx).unwrap();
    assert_eq!(
        p.read_with(cx, |p, _| p.selected_id()),
        Some("medium".into())
    );
    keys(cx, &fx, "down");
    keys(cx, &fx, "escape");
    assert!(picker(cx).is_none());
    assert_eq!(view(cx, &fx), ViewMode::Details, "Escape changes nothing");
    assert_eq!(folder_tile_size(cx, &fx), Medium);

    run(cx, &fx, CommandId::SetTileSize);
    let backdrop = find(cx, &fx, "option-picker-backdrop").unwrap();
    click(
        cx,
        &fx,
        point(backdrop.left() + px(5.), backdrop.bottom() - px(5.)),
    );
    assert!(picker(cx).is_none(), "a press outside closes it");
    assert_eq!(folder_tile_size(cx, &fx), Medium);
}

/// `view.setListColumns`: offered only with Folder Peek off; Up and Down
/// wrap, and Enter sets `listViewColumns`.
#[gpui_kit::test]
fn set_list_view_column_count_picks_from_auto_to_four(cx: &mut TestAppContext) {
    let fx = fixture(cx, 3, (1100., 700.), |s| {
        s.folder_peek = false;
        s.list_view_columns = 1;
    });
    run(cx, &fx, CommandId::SetListColumns);
    let p = fx
        .ws
        .read_with(cx, |ws, _| ws.option_picker())
        .expect("opened");
    assert_eq!(
        p.read_with(cx, |p, _| p.labels()),
        ["Auto", "1 Column", "2 Columns", "3 Columns", "4 Columns"]
    );
    assert_eq!(p.read_with(cx, |p, _| p.selected_id()), Some("1".into()));
    keys(cx, &fx, "up");
    keys(cx, &fx, "up");
    assert_eq!(
        p.read_with(cx, |p, _| p.selected_id()),
        Some("4".into()),
        "wraps"
    );
    keys(cx, &fx, "enter");
    assert_eq!(
        cx.read(|cx| AppState::get(cx).settings.list_view_columns),
        4
    );
}

/// `folderViewsStore.reloadFromDisk`: the WebView (or a hand edit) changing
/// `folder-views.json` applies live.
#[gpui_kit::test]
fn an_external_folder_views_edit_applies_live(cx: &mut TestAppContext) {
    use explorer_gpui::domain::thumbnails::ThumbnailSize::*;
    let fx = fixture(cx, 3, (1100., 700.), |_| {});
    run(cx, &fx, CommandId::ViewTiles);
    assert_eq!(tile_layout(cx, &fx), layout_at(cx, Small));
    fs::write(
        fx.config.join("folder-views.json"),
        serde_json::json!({ s(&fx.root): { "thumbnailSize": "xlarge" } }).to_string(),
    )
    .unwrap();
    assert_eq!(fx.config_watch.changed("folder-views.json"), 1);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    settle(cx, &fx);
    assert_eq!(folder_tile_size(cx, &fx), XLarge);
    assert_eq!(tile_layout(cx, &fx), layout_at(cx, XLarge));
}

/// DEVSYNC-3 (`manualHiddenStore.reloadFromDisk`, #2130): another writer
/// hiding a name in this pane's folder hides it here without a restart,
/// while this window's unsaved change to another folder (refused while the
/// file was broken) survives and is written; a folder removed elsewhere
/// stays removed, and deleting the file is a reset.
#[gpui_kit::test]
fn an_external_manual_hidden_edit_applies_live_and_keeps_unsaved_folders(cx: &mut TestAppContext) {
    let fx = fixture(cx, 3, (1100., 700.), |_| {});
    let file = fx.config.join("manual-hidden.json");
    let root = s(&fx.root);
    let hidden = |cx: &mut TestAppContext, folder: &str, name: &str| {
        cx.read(|cx| AppState::get(cx).manual_hidden.is_hidden(folder, name))
    };
    let announce = |cx: &mut TestAppContext| {
        assert_eq!(fx.config_watch.changed("manual-hidden.json"), 1);
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(200));
        settle(cx, &fx);
    };
    let listed = |cx: &mut TestAppContext| rows(cx, &fx).contains(&s(&fx.root.join(name(1))));

    fs::write(&file, serde_json::json!({ "/gone": ["old"] }).to_string()).unwrap();
    announce(cx);
    assert!(
        hidden(cx, "/gone", "old"),
        "another writer's folder applies"
    );

    // The file breaks; this window hides a name in `/mine`: refused, so
    // unsaved, and the user's text is left alone.
    fs::write(&file, "{broken").unwrap();
    announce(cx);
    assert!(hidden(cx, "/gone", "old"), "a broken file is not adopted");
    cx.update(|cx| AppState::update_manual_hidden(cx, |m| m.hide("/mine", ["kept"])));
    assert_eq!(fs::read_to_string(&file).unwrap(), "{broken");

    // Another writer fixes the file: hides a name in this pane's folder and
    // drops `/gone`.
    fs::write(&file, serde_json::json!({ &root: [name(1)] }).to_string()).unwrap();
    assert!(listed(cx));
    announce(cx);
    assert!(!listed(cx), "the pane hides it without a restart");
    assert!(hidden(cx, "/mine", "kept"), "the unsaved folder survives");
    assert!(
        !hidden(cx, "/gone", "old"),
        "a removed folder stays removed"
    );
    let saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        saved,
        serde_json::json!({ &root: [name(1)], "/mine": ["kept"] }),
        "the unsaved folder is written with the other writer's"
    );

    fs::remove_file(&file).unwrap();
    announce(cx);
    assert!(listed(cx), "deleting the file is a reset");
    assert!(!hidden(cx, "/mine", "kept"));
    assert!(!file.exists(), "a read writes nothing");
}

// ── Listing revisions (`listing-revisions.spec`) ───────────────────────────

fn status_texts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let want = gpui_kit::ElementId::from(SharedString::from("status-bar"));
    with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible() && t.path().contains(&want))
            .map(|t| t.text().to_string())
            .collect()
    })
}

/// The listing as drawn: every row's path, in display order.
fn rows(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    pane(cx, fx).read_with(cx, |p, _| {
        (0..p.state.len()).map(|i| p.state.path_at(i)).collect()
    })
}

fn selected_paths(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    pane(cx, fx).read_with(cx, |p, _| {
        p.state
            .selected_entries()
            .into_iter()
            .map(|(p, _)| p)
            .collect()
    })
}

fn watcher_refresh(cx: &mut TestAppContext, fx: &Fixture) {
    assert_eq!(fx.watcher.changed(&fx.root), 1, "the folder is watched");
    // Past the debounce and the busy-folder cadence (one rescan per 2 s).
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(2500));
    settle(cx, fx);
}

/// `listing-revisions.spec`, in Details, List and Tiles. The WebView checks
/// that an unchanged refresh keeps its listing object; here the listing
/// reconciles in explorer-core (`reconcile_arena`), and what the user sees
/// is checked: a refresh that finds the folder unchanged keeps the rows,
/// their order and the selection; a change adds the new row, which draws,
/// counts in the status bar and selects on a click.
#[gpui_kit::test]
fn an_unchanged_refresh_keeps_the_listing_and_a_change_updates_it(cx: &mut TestAppContext) {
    for (view, tag) in [
        (CommandId::ViewDetails, "details"),
        (CommandId::ViewList, "list"),
        (CommandId::ViewTiles, "tiles"),
    ] {
        let fx = fixture(cx, 3, (1100., 700.), |_| {});
        run(cx, &fx, view);
        let first = entry(cx, &fx, &name(1)).expect("drawn");
        click(cx, &fx, first.center());
        let before = rows(cx, &fx);
        watcher_refresh(cx, &fx);
        assert_eq!(
            rows(cx, &fx),
            before,
            "{tag}: an unchanged folder keeps its rows"
        );
        assert_eq!(
            selected_paths(cx, &fx),
            [s(&fx.root.join(name(1)))],
            "{tag}"
        );
        let new = format!("revision-{tag}.txt");
        fs::write(fx.root.join(&new), "").unwrap();
        watcher_refresh(cx, &fx);
        assert_eq!(rows(cx, &fx).len(), 4, "{tag}: the new file is listed");
        assert_eq!(
            selected_paths(cx, &fx),
            [s(&fx.root.join(name(1)))],
            "{tag}: the selection survives the change"
        );
        let row = entry(cx, &fx, &new).unwrap_or_else(|| panic!("{tag}: the new row draws"));
        assert!(
            status_texts(cx, &fx).iter().any(|t| t.contains("4 items")),
            "{tag}: {:?}",
            status_texts(cx, &fx)
        );
        click(cx, &fx, row.center());
        assert_eq!(selected_paths(cx, &fx), [s(&fx.root.join(&new))], "{tag}");
        assert!(
            status_texts(cx, &fx)
                .iter()
                .any(|t| t.contains("1 selected")),
            "{tag}: {:?}",
            status_texts(cx, &fx)
        );
    }
}

// ── More of `list-column-flow.spec` ────────────────────────────────────────

/// "retained List tabs preserve horizontal offset", "context targets
/// entries ... after sideways scrolling" and "typeahead ... reveal a
/// distant unmounted entry": a flow scrolled sideways keeps its offset
/// across a tab switch; a right-click lands on the entry drawn under the
/// pointer; type-ahead reveals an entry far past the drawn window.
#[gpui_kit::test]
fn a_sideways_flow_keeps_its_offset_and_targets_what_is_under_the_pointer(cx: &mut TestAppContext) {
    let fx = fixture(cx, 400, (1100., 700.), |_| {});
    run(cx, &fx, CommandId::ViewList);
    wheel_px(cx, &fx, 0., 900.);
    let offset = flow_offset(cx, &fx);
    assert!(offset > 0., "the wheel scrolled the flow sideways");
    keys(cx, &fx, "ctrl-t");
    keys(cx, &fx, "ctrl-shift-tab");
    assert_eq!(
        flow_offset(cx, &fx),
        offset,
        "the retained tab kept its offset"
    );

    let list = list_box(cx, &fx);
    let mid = list.center().x;
    let target = (0..400)
        .find(|&i| {
            entry(cx, &fx, &name(i))
                .is_some_and(|b| b.center().x > mid && list.contains(&b.center()))
        })
        .expect("an entry drawn right of centre");
    assert!(target > 0, "scrolled past the first column");
    let at = entry(cx, &fx, &name(target)).unwrap().center();
    right_click_at(cx, &fx, at);
    assert_eq!(selected_paths(cx, &fx), [s(&fx.root.join(name(target)))]);
    assert!(
        menu_labels(cx, &fx, "popup-menu").contains(&"Rename".to_string()),
        "the file menu opened for it"
    );
    keys(cx, &fx, "escape");

    type_text(cx, &fx, "file-0399");
    assert_eq!(cursor(cx, &fx), Some(399));
    let last = entry(cx, &fx, &name(399)).expect("type-ahead drew the distant entry");
    assert!(list.contains(&last.center()), "{last:?} inside {list:?}");

    // "creation reveals slot zero": a new folder's row is the flow's first
    // slot, scrolled back into view with its editor.
    assert!(flow_offset(cx, &fx) > 0.);
    keys(cx, &fx, "ctrl-shift-n");
    assert_eq!(flow_offset(cx, &fx), 0., "slot zero revealed");
    let editor = find(cx, &fx, "rename-editor").expect("the create row's editor draws");
    assert!(
        list.contains(&editor.center()),
        "{editor:?} inside {list:?}"
    );
    keys(cx, &fx, "escape");
}

/// PIX-4(m): the classic List (`ListView.svelte`, Folder Peek off) lays
/// its rows `align-items: start`, so an entry sits at its slot's top, as
/// tall as its content: the name's 19.5px line (or a 48px thumbnail) in
/// 4px padding and 1px borders, 29.5px (58); the create row's
/// `.list-inline-new-folder` the same round its 24px field, 34px (58).
/// Headless WebKit; the capture new-folder-list-classic had GPUI's rows at
/// y68 for the WebView's y65 (the flow's 2px centring margin at 140%). A
/// selected entry keeps its rounded corners, so its accent bar's ends
/// curve (`.list-item:where(.selected)`); Details squares them.
#[gpui_kit::test]
fn classic_list_entries_sit_at_their_slots_top(cx: &mut TestAppContext) {
    for thumbs in [false, true] {
        let fx = fixture(cx, 12, (1100., 600.), move |s| {
            s.folder_peek = false;
            s.row_thumbnails = thumbs;
        });
        run(cx, &fx, CommandId::ViewList);
        let (entry_h, create_h, slot) = if thumbs {
            (58., 58., 62.)
        } else {
            (29.5, 34., 30.)
        };
        let list = list_box(cx, &fx);
        let first = entry(cx, &fx, &name(0)).expect("first entry");
        let near = |a: Pixels, b: f32| (f32::from(a) - b).abs() <= 0.5;
        assert!(
            near(first.top() - list.top(), 6.) && near(first.size.height, entry_h),
            "thumbnails {thumbs}: {first:?} in {list:?}"
        );
        let below = (1..12)
            .filter_map(|i| entry(cx, &fx, &name(i)))
            .map(|b| b.top())
            .filter(|&t| t > first.top())
            .min()
            .expect("a second row");
        assert!(
            near(below - first.top(), slot),
            "thumbnails {thumbs}: pitch"
        );
        click(cx, &fx, first.center());
        let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
        let device = |v: Pixels| (f32::from(v) * scale).round();
        let fill = quads
            .iter()
            .rev()
            .find(|q| {
                q.bounds.origin.y.0.round() == device(first.origin.y)
                    && q.bounds.size.height.0.round() == device(first.size.height)
                    && !q.background.is_transparent()
            })
            .expect("the selected entry's box");
        assert!(
            fill.corner_radii.top_left.0 > 0. && fill.corner_radii.bottom_left.0 > 0.,
            "thumbnails {thumbs}: rounded left corners: {:?}",
            fill.corner_radii
        );
        keys(cx, &fx, "ctrl-shift-n");
        let row = find(cx, &fx, "create-row").expect("the create row");
        assert!(
            near(row.top() - list.top(), 6.) && near(row.size.height, create_h),
            "thumbnails {thumbs}: create row {row:?} in {list:?}"
        );
        keys(cx, &fx, "escape");
    }
}

/// "creation reveals slot zero" / `NEW_FOLDER_SENTINEL`: in every view the
/// new folder's editor is the first slot, ahead of the folder's first
/// entry and inside the list, and Enter creates the typed name. Covers the
/// List flow plain and with a card open, classic List, and Tiles plain,
/// with a panel open and classic.
#[gpui_kit::test]
fn a_new_folder_is_named_in_the_first_slot_of_every_view(cx: &mut TestAppContext) {
    for (label, view, peek, open) in [
        ("details", CommandId::ViewDetails, true, false),
        ("list", CommandId::ViewList, true, false),
        ("list-card", CommandId::ViewList, true, true),
        ("list-classic", CommandId::ViewList, false, false),
        ("tiles", CommandId::ViewTiles, true, false),
        ("tiles-panel", CommandId::ViewTiles, true, true),
        ("tiles-classic", CommandId::ViewTiles, false, false),
    ] {
        let fx = fixture_with(
            cx,
            |root| {
                fs::create_dir(root.join("a-folder")).unwrap();
                fs::write(root.join("a-folder").join("inside.md"), "x").unwrap();
                for i in 0..6 {
                    fs::write(root.join(name(i)), "x").unwrap();
                }
            },
            (1100., 700.),
            |s| s.folder_peek = peek,
        );
        run(cx, &fx, view);
        if open {
            let folder = s(&fx.root.join("a-folder"));
            pane(cx, &fx).update(cx, |p, cx| p.toggle_peek(&folder, cx));
            settle(cx, &fx);
            assert!(
                entry(cx, &fx, "a-folder/inside.md").is_some(),
                "{label}: the peek is open"
            );
        }
        let first = entry(cx, &fx, "a-folder").expect("first entry");
        let list = list_box(cx, &fx);
        keys(cx, &fx, "ctrl-shift-n");
        let row = find(cx, &fx, "create-row").unwrap_or_else(|| panic!("{label}: create row"));
        let editor = find(cx, &fx, "rename-editor").unwrap_or_else(|| panic!("{label}: editor"));
        assert!(
            list.contains(&editor.center()),
            "{label}: {editor:?} in {list:?}"
        );
        assert!(
            row.contains(&editor.center()),
            "{label}: the editor is in its row"
        );
        assert!(
            (row.origin.x - first.origin.x).abs() < px(30.)
                && (row.origin.y - first.origin.y).abs() < px(30.),
            "{label}: the create row {row:?} takes the first slot {first:?}"
        );
        let shifted = entry(cx, &fx, "a-folder").expect("the folder still draws");
        assert!(
            !row.intersects(&shifted),
            "{label}: the first entry moved aside: {shifted:?} vs {row:?}"
        );
        type_text(cx, &fx, "Fresh");
        keys(cx, &fx, "enter");
        assert!(fx.root.join("Fresh").is_dir(), "{label}: Enter created it");
        assert!(
            find(cx, &fx, "create-row").is_none(),
            "{label}: the row left"
        );
    }
}

/// `inline-new-folder-row-layout.spec` (#2054): with row thumbnails on,
/// the create row is a real row's twin in Details and List, Folder Peek on
/// and off: the same height, the same 48px icon box at the same offset,
/// the editor where the name starts, and in Details the editor inside the
/// Name column.
#[gpui_kit::test]
fn the_new_folder_row_keeps_a_real_rows_layout(cx: &mut TestAppContext) {
    for (label, view, peek) in [
        ("details", CommandId::ViewDetails, true),
        ("details-classic", CommandId::ViewDetails, false),
        ("list", CommandId::ViewList, true),
        ("list-classic", CommandId::ViewList, false),
    ] {
        let fx = fixture_with(
            cx,
            |root| {
                fs::create_dir(root.join("vacation")).unwrap();
                fs::write(root.join("vacation").join("a.md"), "x").unwrap();
                fs::write(root.join(name(0)), "x").unwrap();
            },
            (1100., 700.),
            |s| {
                s.folder_peek = peek;
                s.row_thumbnails = true;
            },
        );
        run(cx, &fx, view);
        let real_row = entry(cx, &fx, "vacation").expect("the folder's row");
        let real_icon = find(cx, &fx, format!("icon-{}", s(&fx.root.join("vacation"))))
            .expect("the folder's icon box");
        let zoom = real_icon.size.width / px(48.);
        assert!(
            (zoom - 1.0).abs() < 0.01,
            "{label}: a 48px icon box: {real_icon:?}"
        );
        keys(cx, &fx, "ctrl-shift-n");
        let row = find(cx, &fx, "create-row").unwrap_or_else(|| panic!("{label}: create row"));
        let icon = find(cx, &fx, "create-icon").expect("its icon box");
        let editor = find(cx, &fx, "rename-editor").expect("its editor");
        let near = |a: Pixels, b: Pixels| (a - b).abs() <= px(1.);
        assert!(
            near(row.size.height, real_row.size.height),
            "{label}: height {row:?} vs {real_row:?}"
        );
        assert!(
            near(icon.size.width, real_icon.size.width)
                && near(icon.size.height, real_icon.size.height),
            "{label}: icon box {icon:?} vs {real_icon:?}"
        );
        assert!(
            near(icon.left() - row.left(), real_icon.left() - real_row.left())
                && near(icon.top() - row.top(), real_icon.top() - real_row.top()),
            "{label}: icon offset {icon:?} in {row:?} vs {real_icon:?} in {real_row:?}"
        );
        // A real row's name starts one gap after its icon box (10px in
        // Details, 8px in List); the typed
        // text starts there, the box pulled left by its 1px border and
        // 6px padding (`.new-folder-input`, `margin-left: -7px`; the
        // spec's `inputTextLeft`).
        let input = find(cx, &fx, "new-folder-input").expect("its input box");
        assert!(
            near(
                input.left() + px(7.) - row.left(),
                real_icon.right() + px(if view == CommandId::ViewList { 8. } else { 10. })
                    - real_row.left()
            ),
            "{label}: the editor's text {input:?} starts where a name does"
        );
        if view == CommandId::ViewDetails {
            let name_end = with_window(cx, &fx, |w, _| {
                w.try_find(("col-sep", 0usize)).map(|e| e.bounds())
            })
            .expect("the Name column's edge");
            assert!(
                editor.right() <= name_end.left() + px(4.),
                "{label}: the editor {editor:?} stays in the Name column ({name_end:?})"
            );
        }
        keys(cx, &fx, "escape");
        assert!(
            find(cx, &fx, "create-row").is_none(),
            "{label}: Escape cancels"
        );
    }
}

/// "handles empty folders": New Folder in an empty folder names it in the
/// first slot of the List flow too, and Enter creates it.
#[gpui_kit::test]
fn a_new_folder_in_an_empty_folder_is_named_in_place(cx: &mut TestAppContext) {
    for (label, view) in [
        ("details", CommandId::ViewDetails),
        ("list", CommandId::ViewList),
        ("tiles", CommandId::ViewTiles),
    ] {
        let fx = fixture(cx, 0, (1100., 700.), |_| {});
        run(cx, &fx, view);
        keys(cx, &fx, "ctrl-shift-n");
        let list = list_box(cx, &fx);
        let editor = find(cx, &fx, "rename-editor").unwrap_or_else(|| panic!("{label}: editor"));
        assert!(
            list.contains(&editor.center()),
            "{label}: {editor:?} in {list:?}"
        );
        type_text(cx, &fx, "First");
        keys(cx, &fx, "enter");
        assert!(fx.root.join("First").is_dir(), "{label}: created");
        assert!(entry(cx, &fx, "First").is_some(), "{label}: listed");
    }
}

fn mouse(cx: &mut TestAppContext, fx: &Fixture, event: gpui_kit::PlatformInput) {
    with_window(cx, fx, |w, cx| {
        w.dispatch_event(event, cx);
    });
    settle(cx, fx);
}

/// A left-button band from `from` to `to`, moved in steps as a hand does.
fn band(cx: &mut TestAppContext, fx: &Fixture, from: Point<Pixels>, to: Point<Pixels>) {
    let at = |position, pressed_button| {
        gpui_kit::MouseMoveEvent {
            position,
            pressed_button,
            modifiers: Modifiers::default(),
        }
        .to_platform_input()
    };
    mouse(cx, fx, at(from, None));
    mouse(
        cx,
        fx,
        gpui_kit::MouseDownEvent {
            button: gpui_kit::MouseButton::Left,
            position: from,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    for step in 1..=4 {
        let f = step as f32 / 4.0;
        let p = point(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f);
        mouse(cx, fx, at(p, Some(gpui_kit::MouseButton::Left)));
    }
    mouse(
        cx,
        fx,
        gpui_kit::MouseUpEvent {
            button: gpui_kit::MouseButton::Left,
            position: to,
            modifiers: Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input(),
    );
}

/// The entries drawn inside the list, by index.
fn drawn_entries(
    cx: &mut TestAppContext,
    fx: &Fixture,
    count: usize,
) -> Vec<(usize, Bounds<Pixels>)> {
    let list = list_box(cx, fx);
    (0..count)
        .filter_map(|i| entry(cx, fx, &name(i)).map(|b| (i, b)))
        .filter(|(_, b)| list.contains(&b.center()))
        .collect()
}

/// "sideways marquee uses global indices": scrolled sideways, a band from
/// the gap beside a column across into the next selects exactly the
/// entries it overlaps, by their real paths; "context targets ... gaps":
/// a right press in that gap opens the folder's menu and selects nothing.
#[gpui_kit::test]
fn a_sideways_band_and_gap_press_target_what_is_under_the_pointer(cx: &mut TestAppContext) {
    let fx = fixture(cx, 400, (1100., 700.), |_| {});
    run(cx, &fx, CommandId::ViewList);
    wheel_px(cx, &fx, 0., 1500.);
    assert!(flow_offset(cx, &fx) > 0.);
    let list = list_box(cx, &fx);
    let shown = drawn_entries(cx, &fx, 400);
    let (i0, a) = *shown
        .iter()
        .find(|(_, b)| b.left() > list.left() + px(40.))
        .expect("a column right of the pane's edge");
    assert!(i0 > 20, "scrolled past the first columns: {i0}");
    let from = point(a.left() - px(6.), a.top() + px(4.));
    let to = point(a.right() + px(120.), a.top() + px(100.));
    let rect = Bounds::from_corners(from, to);
    let mut want: Vec<String> = shown
        .iter()
        .filter(|(_, b)| b.intersects(&rect))
        .map(|(i, _)| s(&fx.root.join(name(*i))))
        .collect();
    want.sort();
    assert!(want.len() >= 6, "the band spans two columns: {want:?}");
    band(cx, &fx, from, to);
    let mut got = selected_paths(cx, &fx);
    got.sort();
    assert_eq!(got, want);

    keys(cx, &fx, "escape");
    right_click_at(cx, &fx, from);
    assert!(
        selected_paths(cx, &fx).is_empty(),
        "a gap press selects nothing"
    );
    let labels = menu_labels(cx, &fx, "popup-menu");
    assert!(
        labels.contains(&"New folder".to_string()) && !labels.contains(&"Rename".to_string()),
        "the folder's own menu: {labels:?}"
    );
    keys(cx, &fx, "escape");
}

/// "fractional wheel deltas scroll symmetrically in both directions".
#[gpui_kit::test]
fn fractional_wheel_steps_scroll_the_flow_back_to_where_they_began(cx: &mut TestAppContext) {
    let fx = fixture(cx, 400, (1100., 700.), |_| {});
    run(cx, &fx, CommandId::ViewList);
    wheel_px(cx, &fx, 0., 300.);
    let start = flow_offset(cx, &fx);
    for _ in 0..7 {
        wheel_px(cx, &fx, 0., 10.5);
    }
    let there = flow_offset(cx, &fx);
    // The fractions carry from step to step: 7 x 10.5 moves 73px, not the
    // 70 that dropping each half pixel would.
    assert!(
        (there - start - 73.0).abs() < 0.6,
        "moved {} from {start}",
        there - start
    );
    for _ in 0..7 {
        wheel_px(cx, &fx, 0., -10.5);
    }
    assert!(
        (flow_offset(cx, &fx) - start).abs() <= 1.0,
        "back to {start}, at {}",
        flow_offset(cx, &fx)
    );
}

/// "endpoint keys select, recompute ranges and re-reveal an unchanged
/// cursor": End on the last entry after the flow was wheeled away brings
/// it back; Shift+Home then selects everything from it to the first.
#[gpui_kit::test]
fn an_endpoint_key_re_reveals_an_unchanged_cursor(cx: &mut TestAppContext) {
    let fx = fixture(cx, 300, (1100., 700.), |_| {});
    run(cx, &fx, CommandId::ViewList);
    let first = entry(cx, &fx, &name(0)).unwrap();
    click(cx, &fx, first.center());
    keys(cx, &fx, "end");
    assert_eq!(cursor(cx, &fx), Some(299));
    let offset = flow_offset(cx, &fx);
    wheel_px(cx, &fx, 0., -100_000.);
    assert_eq!(flow_offset(cx, &fx), 0.);
    assert!(entry(cx, &fx, &name(299)).is_none(), "wheeled away");
    keys(cx, &fx, "end");
    assert_eq!(cursor(cx, &fx), Some(299));
    assert_eq!(flow_offset(cx, &fx), offset, "re-revealed");
    let list = list_box(cx, &fx);
    let last = entry(cx, &fx, &name(299)).expect("drawn again");
    assert!(list.contains(&last.center()));
    keys(cx, &fx, "shift-home");
    assert_eq!(cursor(cx, &fx), Some(0));
    assert_eq!(
        selected_count(cx, &fx),
        300,
        "the range from the end to the start"
    );
    assert_eq!(flow_offset(cx, &fx), 0.);
}

/// "narrow columns retain leading-edge alignment through repeated
/// reveals": in a pane narrower than a column, Down down the first column
/// never scrolls it sideways to show the column's trailing edge.
#[gpui_kit::test]
fn a_narrow_pane_keeps_the_columns_leading_edge(cx: &mut TestAppContext) {
    let fx = fixture(cx, 120, (240., 600.), |s| s.show_sidebar = false);
    run(cx, &fx, CommandId::ViewList);
    let list = list_box(cx, &fx);
    assert!(
        list.size.width < px(260.),
        "narrower than a column: {list:?}"
    );
    let first = entry(cx, &fx, &name(0)).unwrap();
    click(cx, &fx, first.center());
    for i in 1..=3 {
        keys(cx, &fx, "down");
        assert_eq!(cursor(cx, &fx), Some(i));
        assert_eq!(flow_offset(cx, &fx), 0., "step {i}");
    }
}

/// "same-count rename reorders a mounted List without a stale navigation
/// snapshot": renaming the first entry to sort last keeps the count, and
/// the keys then walk the new order.
#[gpui_kit::test]
fn a_rename_that_reorders_the_list_moves_the_keys_with_it(cx: &mut TestAppContext) {
    let fx = fixture(cx, 30, (1100., 700.), |_| {});
    run(cx, &fx, CommandId::ViewList);
    select_name(cx, &fx, &name(0));
    keys(cx, &fx, "f2");
    keys(cx, &fx, &common::field_chord("ctrl-a"));
    type_text(cx, &fx, "zzz.md");
    keys(cx, &fx, "enter");
    assert!(fx.root.join("zzz.md").exists());
    let order = rows(cx, &fx);
    assert_eq!(order.len(), 30);
    assert_eq!(order.last(), Some(&s(&fx.root.join("zzz.md"))));
    keys(cx, &fx, "home");
    assert_eq!(selected_paths(cx, &fx), [s(&fx.root.join(name(1)))]);
    keys(cx, &fx, "end");
    assert_eq!(selected_paths(cx, &fx), [s(&fx.root.join("zzz.md"))]);
    keys(cx, &fx, "up");
    assert_eq!(selected_paths(cx, &fx), [s(&fx.root.join(name(29)))]);
    let shown = entry(cx, &fx, "zzz.md").expect("drawn at its new place");
    let prev = entry(cx, &fx, &name(29)).unwrap();
    assert!(
        shown.top() > prev.top() || shown.left() > prev.left(),
        "after file-0029"
    );
}

/// "... a drop reaches the visible folder": scrolled sideways to the end of
/// the flow, a file dragged onto a folder drawn there moves into that
/// folder, not into whatever sat at that point before the scroll.
#[gpui_kit::test]
fn a_drop_after_a_sideways_scroll_reaches_the_folder_under_it(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        |root| {
            for i in 0..300 {
                fs::create_dir(root.join(format!("folder-{i:04}"))).unwrap();
            }
            for i in 0..5 {
                fs::write(root.join(name(i)), "x").unwrap();
            }
        },
        (1100., 700.),
        |_| {},
    );
    run(cx, &fx, CommandId::ViewList);
    let first = entry(cx, &fx, "folder-0000").unwrap();
    click(cx, &fx, first.center());
    keys(cx, &fx, "end");
    assert!(flow_offset(cx, &fx) > 0., "scrolled to the end");
    let list = list_box(cx, &fx);
    let target = (0..300)
        .rev()
        .map(|i| format!("folder-{i:04}"))
        .find(|f| entry(cx, &fx, f).is_some_and(|b| list.contains(&b.center())))
        .expect("a folder drawn at the end");
    let (from, to) = (entry_id(&fx, &name(4)), entry_id(&fx, &target));
    with_window(cx, &fx, |w, cx| {
        let (a, b) = (w.find(from).bounds(), w.find(to).bounds());
        w.drag(a.center(), b.center(), cx);
    });
    settle(cx, &fx);
    assert!(
        fx.root.join(&target).join(name(4)).exists(),
        "moved into {target}"
    );
    assert!(!fx.root.join(name(4)).exists());
}

/// `filelist.spec` "copy (.in-clipboard) styling persists across a view
/// switch", and "selection persists when switching view via the command
/// palette": a copied entry keeps its mark and its selection in Details,
/// List and Tiles; a Cut replaces the mark with the dimmed cut look.
#[gpui_kit::test]
fn a_copied_entry_keeps_its_mark_and_selection_across_views(cx: &mut TestAppContext) {
    let fx = fixture(cx, 5, (1100., 700.), |_| {});
    let copied = s(&fx.root.join(name(1)));
    select_name(cx, &fx, &name(1));
    keys(cx, &fx, "ctrl-c");
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
        CommandId::ViewDetails,
    ] {
        run(cx, &fx, view);
        assert!(
            drawn(cx, &fx, format!("copied-{copied}")),
            "{view:?}: marked"
        );
        assert!(
            !drawn(cx, &fx, format!("copied-{}", s(&fx.root.join(name(2))))),
            "{view:?}: only the copied entry"
        );
        assert_eq!(
            selected_paths(cx, &fx),
            std::slice::from_ref(&copied),
            "{view:?}"
        );
    }
    keys(cx, &fx, "ctrl-x");
    assert!(
        !drawn(cx, &fx, format!("copied-{copied}")),
        "a cut is not marked copied"
    );
    assert!(
        drawn(cx, &fx, format!("ghost-{copied}")),
        "it is dimmed instead"
    );
}

/// `linked-folder-tile-size.spec` (#1044): a symlinked folder's tile icon
/// is a real folder's size at every tile size (48, 64, 96, 128px).
#[cfg(unix)]
#[gpui_kit::test]
fn a_linked_folders_tile_icon_matches_a_real_folders_at_every_size(cx: &mut TestAppContext) {
    use explorer_gpui::domain::thumbnails::ThumbnailSize;
    for (size, want) in [
        (ThumbnailSize::Small, 48.),
        (ThumbnailSize::Medium, 64.),
        (ThumbnailSize::Large, 96.),
        (ThumbnailSize::XLarge, 128.),
    ] {
        let fx = fixture_with(
            cx,
            |root| {
                fs::create_dir(root.join("Real")).unwrap();
                fs::write(root.join("Real").join("a.md"), "x").unwrap();
                std::os::unix::fs::symlink(root.join("Real"), root.join("Linked")).unwrap();
            },
            (1100., 700.),
            |s| s.thumbnail_size = size.as_str().into(),
        );
        run(cx, &fx, CommandId::ViewTiles);
        let icon = |cx: &mut TestAppContext, n: &str| {
            find(cx, &fx, format!("icon-{}", s(&fx.root.join(n))))
                .unwrap_or_else(|| panic!("{size:?}: {n}'s icon"))
        };
        let (real, linked) = (icon(cx, "Real"), icon(cx, "Linked"));
        assert_eq!(linked.size, real.size, "{size:?}");
        assert!(
            (f32::from(real.size.width) - want).abs() < 1.0,
            "{size:?}: {real:?} is {want}px"
        );
    }
}

/// #2127/#2128: a symlink reads as a link in every view. A link to a file,
/// a folder or nothing carries the link badge (folders too); a file link
/// wears its target's icon even though its own name has no extension.
#[cfg(unix)]
#[gpui_kit::test]
fn a_symlink_wears_its_targets_icon_and_the_link_badge_in_every_view(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        |root| {
            fs::create_dir(root.join("sub")).unwrap();
            fs::write(root.join("sub").join("notes.html"), "x").unwrap();
            fs::write(root.join("plain.txt"), "x").unwrap();
            let link = std::os::unix::fs::symlink;
            link(root.join("sub").join("notes.html"), root.join("pagelink")).unwrap();
            link(root.join("sub"), root.join("folderlink")).unwrap();
            link(root.join("nowhere"), root.join("brokenlink")).unwrap();
        },
        (1400., 800.),
        |_| {},
    );
    let html_icons = |cx: &mut TestAppContext, row: &str| {
        let row_id = gpui_kit::ElementId::from(entry_id(&fx, row));
        let icon_id = gpui_kit::ElementId::from(SharedString::from("icon-html"));
        with_window(cx, &fx, move |w, _| {
            gpui_kit::base::test_support::snapshots(w)
                .iter()
                .filter(|e| e.path().contains(&row_id) && e.path().last() == Some(&icon_id))
                .count()
        })
    };
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        run(cx, &fx, view);
        for link in ["pagelink", "folderlink", "brokenlink"] {
            assert!(
                drawn(cx, &fx, format!("link-{}", s(&fx.root.join(link)))),
                "{view:?}: {link} has the link badge"
            );
        }
        for plain in ["plain.txt", "sub"] {
            assert!(
                !drawn(cx, &fx, format!("link-{}", s(&fx.root.join(plain)))),
                "{view:?}: {plain} is not a link"
            );
        }
        assert_eq!(
            html_icons(cx, "pagelink"),
            1,
            "{view:?}: the link to notes.html wears the web-document icon"
        );
        assert_eq!(
            html_icons(cx, "brokenlink"),
            0,
            "{view:?}: a broken link keeps its own"
        );
    }
}

/// `L:trace-virtual-viewport`: a cursor revealed by a keyboard jump stays
/// in view when the list shrinks under it (a preview dock opening below),
/// in Details, List and Tiles.
#[gpui_kit::test]
fn a_revealed_cursor_stays_in_view_when_the_list_shrinks(cx: &mut TestAppContext) {
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        let fx = fixture(cx, 300, (1100., 800.), |s| {
            s.preview_pane_position = "bottom".into();
            s.preview_pane_height = 380.;
        });
        run(cx, &fx, view);
        let first = entry(cx, &fx, &name(0)).unwrap();
        click(cx, &fx, first.center());
        keys(cx, &fx, "ctrl-end");
        assert_eq!(cursor(cx, &fx), Some(299));
        let before = list_box(cx, &fx);
        run(cx, &fx, CommandId::TogglePreviewPane);
        settle(cx, &fx);
        let list = list_box(cx, &fx);
        assert!(
            list.size.height < before.size.height - px(100.),
            "{view:?}: the dock shrank the list: {before:?} -> {list:?}"
        );
        let last = entry(cx, &fx, &name(299))
            .unwrap_or_else(|| panic!("{view:?}: the cursor row is drawn"));
        assert!(
            last.top() >= list.top() - px(1.) && last.bottom() <= list.bottom() + px(1.),
            "{view:?}: {last:?} inside {list:?}"
        );
        // A deliberate wheel takes the scroll over: the next resize keeps
        // where the user scrolled to.
        run(cx, &fx, CommandId::TogglePreviewPane);
        wheel_px(cx, &fx, 0., -100_000.);
        assert!(
            entry(cx, &fx, &name(0)).is_some(),
            "{view:?}: wheeled to the start"
        );
        run(cx, &fx, CommandId::TogglePreviewPane);
        assert!(
            entry(cx, &fx, &name(0)).is_some(),
            "{view:?}: the resize kept the manual scroll"
        );
        if view == CommandId::ViewDetails {
            // So does a pointer: a press on the scrollbar's track.
            run(cx, &fx, CommandId::TogglePreviewPane);
            keys(cx, &fx, "ctrl-end");
            assert!(entry(cx, &fx, &name(0)).is_none());
            let strip = with_window(cx, &fx, |w, _| {
                w.within("details-vbar")
                    .try_find("scrollbar-strip")
                    .map(|e| e.bounds())
            })
            .expect("the rows' scrollbar");
            click(cx, &fx, point(strip.center().x, strip.top() + px(3.)));
            assert!(
                entry(cx, &fx, &name(0)).is_some(),
                "the track press scrolled up"
            );
            run(cx, &fx, CommandId::TogglePreviewPane);
            assert!(
                entry(cx, &fx, &name(0)).is_some(),
                "the resize kept the pointer's scroll"
            );
        }
    }
}

/// Rows per column from the drawn entries, wherever the flow is scrolled.
fn drawn_rows(cx: &mut TestAppContext, fx: &Fixture, count: usize) -> usize {
    let shown = drawn_entries(cx, fx, count);
    let left = shown
        .iter()
        .map(|(_, b)| b.left())
        .fold(px(f32::MAX), |a, b| a.min(b));
    shown
        .iter()
        .filter(|(_, b)| (b.left() - left).abs() < px(2.))
        .count()
}

/// "every painted resize frame follows actual scrollport height" and
/// "hidden-tab resize uses live rows on activation and preserves manual
/// scroll intent": a bottom dock shrinks the List flow to fewer rows per
/// column at once; a tab hidden while it opened shows the new rows on
/// return and keeps its sideways scroll.
#[gpui_kit::test]
fn the_flow_follows_the_lists_height_in_shown_and_hidden_tabs(cx: &mut TestAppContext) {
    let fx = fixture(cx, 600, (1100., 800.), |s| {
        s.preview_pane_position = "bottom".into();
        s.preview_pane_height = 300.;
    });
    run(cx, &fx, CommandId::ViewList);
    let tall = drawn_rows(cx, &fx, 600);
    run(cx, &fx, CommandId::TogglePreviewPane);
    let short = drawn_rows(cx, &fx, 600);
    assert!(short < tall, "fewer rows under the dock: {tall} -> {short}");
    let list = list_box(cx, &fx);
    for (_, b) in drawn_entries(cx, &fx, 600) {
        assert!(
            b.bottom() <= list.bottom() + px(1.),
            "{b:?} inside {list:?}"
        );
    }
    run(cx, &fx, CommandId::TogglePreviewPane);
    assert_eq!(drawn_rows(cx, &fx, 600), tall);

    wheel_px(cx, &fx, 0., 4000.);
    let offset = flow_offset(cx, &fx);
    assert!(offset > 2000., "scrolled far sideways: {offset}");
    keys(cx, &fx, "ctrl-t");
    run(cx, &fx, CommandId::TogglePreviewPane);
    keys(cx, &fx, "ctrl-shift-tab");
    // macOS draws the tab strip once a second tab exists: the list is
    // shorter by it, so up to two rows fewer fit.
    let live = drawn_rows(cx, &fx, 600);
    if cfg!(target_os = "macos") {
        assert!(
            (short.saturating_sub(2)..=short).contains(&live),
            "the live rows on return: {live} of {short}"
        );
    } else {
        assert_eq!(live, short, "the live rows on return");
    }
    assert!(flow_offset(cx, &fx) > 2000., "the manual scroll kept");
    assert!(entry(cx, &fx, &name(0)).is_none(), "still scrolled away");
}

/// The seven view variants New Folder meets: Details, the List flow
/// (plain and with a card open), classic List, and Tiles (plain, with a
/// panel open, classic).
const VARIANTS: [(&str, CommandId, bool, bool); 7] = [
    ("details", CommandId::ViewDetails, true, false),
    ("list", CommandId::ViewList, true, false),
    ("list-card", CommandId::ViewList, true, true),
    ("list-classic", CommandId::ViewList, false, false),
    ("tiles", CommandId::ViewTiles, true, false),
    ("tiles-panel", CommandId::ViewTiles, true, true),
    ("tiles-classic", CommandId::ViewTiles, false, false),
];

/// `count` files and `a-folder/` (40 files), in `view`, with the folder's
/// peek open when `open`.
fn variant_fixture(
    cx: &mut TestAppContext,
    count: usize,
    (w, h): (f32, f32),
    (view, peek, open): (CommandId, bool, bool),
) -> Fixture {
    let fx = fixture_with(
        cx,
        |root| {
            fs::create_dir(root.join("a-folder")).unwrap();
            for i in 0..40 {
                fs::write(root.join("a-folder").join(format!("in-{i:02}.md")), "x").unwrap();
            }
            for i in 0..count {
                fs::write(root.join(name(i)), "x").unwrap();
            }
        },
        (w, h),
        |s| s.folder_peek = peek,
    );
    run(cx, &fx, view);
    if open {
        let folder = s(&fx.root.join("a-folder"));
        pane(cx, &fx).update(cx, |p, cx| p.toggle_peek(&folder, cx));
        settle(cx, &fx);
    }
    fx
}

/// Batch DV review: a keyboard reveal still owning the scroll when New
/// Folder starts must not drag the view back to the old cursor on a
/// resize; the create row stays in view with its editor, in every variant.
#[gpui_kit::test]
fn a_resize_while_naming_a_new_folder_keeps_its_editor_in_view(cx: &mut TestAppContext) {
    for (label, view, peek, open) in VARIANTS {
        let fx = variant_fixture(cx, 300, (1100., 800.), (view, peek, open));
        let first = entry(cx, &fx, &name(0)).unwrap_or_else(|| panic!("{label}: first file"));
        click(cx, &fx, first.center());
        keys(cx, &fx, "ctrl-end");
        keys(cx, &fx, "ctrl-shift-n");
        assert!(find(cx, &fx, "rename-editor").is_some(), "{label}: editing");
        cx.simulate_window_resize(fx.handle, size(px(1100.), px(560.)));
        settle(cx, &fx);
        let list = list_box(cx, &fx);
        let editor = find(cx, &fx, "rename-editor")
            .unwrap_or_else(|| panic!("{label}: the editor is drawn after the resize"));
        assert!(
            list.contains(&editor.center()),
            "{label}: {editor:?} in {list:?}"
        );
        type_text(cx, &fx, "Kept");
        keys(cx, &fx, "enter");
        assert!(
            fx.root.join("Kept").is_dir(),
            "{label}: typed into the visible row"
        );
    }
}

fn near(a: Pixels, b: Pixels, tolerance: f32) -> bool {
    (f32::from(a) - f32::from(b)).abs() <= tolerance
}

/// Batch DV review: the create tile is `height: fit-content`
/// (`.tile-inline-new-folder`): its box ends under the editor, shorter than
/// a tile, while its grid cell keeps a tile's height, so in a one-column
/// Tiles pane the rows keep one pitch and no tile overlaps another, at
/// every zoom, Folder Peek on and off.
#[gpui_kit::test]
fn a_one_column_tiles_pane_keeps_its_pitch_while_naming_a_new_folder(cx: &mut TestAppContext) {
    for zoom in [100., 125., 150., 200.] {
        for width in [330., 380.] {
            for peek in [true, false] {
                let tag = format!("{zoom}%, {width}px, peek {peek}");
                // The same design width at every zoom: a one-column pane.
                let fx = fixture(cx, 12, (width * zoom as f32 / 100., 700.), |s| {
                    s.folder_peek = peek;
                    s.zoom_level = zoom;
                });
                run(cx, &fx, CommandId::ViewTiles);
                keys(cx, &fx, "ctrl-shift-n");
                let create = find(cx, &fx, "create-row").expect("the create tile");
                let (a, b) = (
                    entry(cx, &fx, &name(0)).expect("row 1"),
                    entry(cx, &fx, &name(1)).expect("row 2"),
                );
                assert!(near(a.left(), b.left(), 0.5), "{tag}: one column");
                let editor = find(cx, &fx, "rename-editor").expect("the editor");
                let z = zoom as f32 / 100.;
                let below = create.bottom() - editor.bottom();
                let pad = pane(cx, &fx).read_with(cx, |p, _| p.state.tile_layout.pad_bottom);
                assert!(
                    near(below, px((pad + 1.) * z), 1.0),
                    "{tag}: the box ends under the editor (fit-content): {below:?}"
                );
                assert!(
                    create.size.height < a.size.height - px(8. * z),
                    "{tag}: the create tile is {:?} tall, a tile {:?}",
                    create.size.height,
                    a.size.height
                );
                // Each row sits on its own snapped edges (131.25px rows at
                // 125% step 131 then 132), so pitches differ by a pixel at
                // most.
                assert!(
                    near(a.top() - create.top(), b.top() - a.top(), 1.0),
                    "{tag}: one pitch: {create:?} {a:?} {b:?}"
                );
                let p = pane(cx, &fx);
                let surface = cx
                    .update_window(fx.handle, |_, w, cx| {
                        common::layout::pane_surface(w, p.read(cx), cx)
                    })
                    .unwrap();
                common::layout::assert_clean(&surface, &format!("{tag}, creating"));
                keys(cx, &fx, "escape");
            }
        }
    }
}

/// Review round 5: Space on the pane's section stop runs the window's
/// Toggle Preview (`<section tabindex="0">` is no native button, so
/// `isNativeControlActivation` leaves it to the command), while on a
/// navigation button Space stays the button's press and on the list the
/// list's own key.
#[gpui_kit::test]
fn space_on_the_section_stop_toggles_the_preview_and_a_button_keeps_it(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        |root| {
            fs::create_dir_all(root.join("sub")).unwrap();
            fs::write(root.join("sub/a.txt"), "x").unwrap();
        },
        (1100., 700.),
        |s| s.show_preview_pane = false,
    );
    let shown =
        |cx: &mut TestAppContext| cx.read(|cx| AppState::get(cx).settings.show_preview_pane);
    let p = pane(cx, &fx);
    let at = |cx: &mut TestAppContext| p.read_with(cx, |p, _| p.state.path().to_string());
    let sub = s(&fx.root.join("sub"));
    p.update(cx, |p, cx| p.navigate(&sub, cx));
    settle(cx, &fx);
    let first = entry(cx, &fx, "sub/a.txt").expect("drawn");
    click(cx, &fx, first.center());
    // The list: Space toggles the preview.
    keys(cx, &fx, "space");
    assert!(shown(cx), "from the list");
    keys(cx, &fx, "space");
    assert!(!shown(cx));
    // The section stop (Tab: the sidebar, then the section).
    let section = p.read_with(cx, |p, _| p.section_stop().clone());
    assert!(tab_until(cx, &fx, "tab", |w, _| section.is_focused(w)));
    keys(cx, &fx, "space");
    assert!(shown(cx), "Space on the section stop toggled the preview");
    keys(cx, &fx, "space");
    assert!(!shown(cx), "and back");
    assert!(
        with_window(cx, &fx, {
            let p = p.clone();
            move |w, cx| p.read(cx).section_stop().is_focused(w)
        }),
        "the section keeps the keyboard"
    );
    // Back: Space is the button's press, not the command.
    keys(cx, &fx, "tab");
    assert!(with_window(cx, &fx, {
        let p = p.clone();
        move |w, cx| p.read(cx).nav_focus(0).is_focused(w)
    }));
    key_event(cx, &fx, true, "space", false);
    key_event(cx, &fx, false, "space", false);
    assert!(!shown(cx), "the button kept Space");
    assert_eq!(at(cx), s(&fx.root), "Space pressed Back");
}

/// Review round 4: the create tile is a `.tile-item` inside the tile
/// surface, so `.tile-surface :global(.tile-item)` (0,3,0) beats
/// `.tile-inline-new-folder` (0,2,0) wherever they conflict: no accent
/// tint (`background: transparent`), a 1px transparent border with a 3px
/// bottom (`--selection-indicator-width`, which no layout changes; Soft
/// Cards' row rules match `[data-region="row"]`, which it is not), and the
/// surface's hover fill (`--subtle-fill-secondary`).
#[gpui_kit::test]
fn the_create_tile_takes_the_tile_surfaces_box_and_no_tint(cx: &mut TestAppContext) {
    use common::paint::{same, top_paint, Paint};
    for layout in [explorer_gpui::domain::layout::DEFAULT_ID, "soft-cards"] {
        for zoom in [100., 150.] {
            let tag = format!("{layout}, {zoom}%");
            let fx = fixture(cx, 12, (1100. * zoom as f32 / 100., 700.), move |s| {
                s.layout_theme = layout.into();
                s.zoom_level = zoom;
            });
            run(cx, &fx, CommandId::ViewTiles);
            keys(cx, &fx, "ctrl-shift-n");
            let create = find(cx, &fx, "create-row").expect("the create tile");
            let editor = find(cx, &fx, "rename-editor").expect("the editor");
            let z = zoom as f32 / 100.;
            let l = pane(cx, &fx).read_with(cx, |p, _| p.state.tile_layout);
            assert!(
                near(
                    editor.top() - create.top(),
                    px((1. + l.pad_top + l.icon() + 4.) * z),
                    0.5
                ),
                "{tag}: a 1px top border over the padding and icon: {create:?} {editor:?}"
            );
            assert!(
                near(
                    create.bottom() - editor.bottom(),
                    px((l.pad_bottom + 1.) * z),
                    0.5
                ),
                "{tag}: the padding and a 1px bottom border under the editor"
            );
            // In the top padding, over the icon: what a plain (unselected,
            // unhovered) tile there shows.
            let plain = name(3);
            let path = s(&fx.root.join(&plain));
            assert!(
                !pane(cx, &fx).read_with(cx, |p, _| p.state.selection.is_selected(&path)),
                "{tag}: {plain} is not selected"
            );
            let first = entry(cx, &fx, &plain).expect("a tile");
            let pad = |b: Bounds<Pixels>| {
                point(
                    f32::from(b.center().x),
                    f32::from(b.top()) + (1. + l.pad_top / 2.) * z,
                )
            };
            let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
            assert_eq!(
                top_paint(&quads, scale, pad(create)),
                top_paint(&quads, scale, pad(first)),
                "{tag}: no tint"
            );
            mouse(
                cx,
                &fx,
                gpui_kit::MouseMoveEvent {
                    position: point(px(pad(create).x), px(pad(create).y)),
                    pressed_button: None,
                    modifiers: Modifiers::default(),
                }
                .to_platform_input(),
            );
            let hover = cx.read(|cx| explorer_gpui::ui::theme::Tokens::get(cx).t.hover);
            let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
            assert!(
                matches!(
                    top_paint(&quads, scale, pad(create)),
                    Some(Paint::Solid(c)) if same(c, explorer_gpui::ui::theme::hsla(hover))
                ),
                "{tag}: the surface's hover fill"
            );
        }
    }
}

/// Batch DV review: a wheel inside an open Tiles panel or a List card
/// takes the scroll over from a keyboard reveal too (both handlers stop
/// the event before the pane sees it): a resize afterwards leaves the
/// panel or card where the wheel put it.
#[gpui_kit::test]
fn a_wheel_inside_a_panel_or_card_releases_the_keyboard_reveal(cx: &mut TestAppContext) {
    for (label, view) in [
        ("tiles", CommandId::ViewTiles),
        ("list", CommandId::ViewList),
    ] {
        let fx = fixture_with(
            cx,
            |root| {
                fs::create_dir(root.join("a-folder")).unwrap();
                for i in 0..60 {
                    fs::write(root.join("a-folder").join(format!("in-{i:02}.md")), "x").unwrap();
                }
            },
            (1100., 800.),
            |s| {
                s.preview_pane_position = "bottom".into();
                s.preview_pane_height = 300.;
            },
        );
        run(cx, &fx, view);
        let folder = s(&fx.root.join("a-folder"));
        pane(cx, &fx).update(cx, |p, cx| p.toggle_peek(&folder, cx));
        settle(cx, &fx);
        let inside = |i: usize| format!("a-folder/in-{i:02}.md");
        let first = entry(cx, &fx, &inside(0)).unwrap_or_else(|| panic!("{label}: open"));
        click(cx, &fx, first.center());
        // The cursor deep inside the panel or card: its content scrolls.
        for _ in 0..59 {
            keys(
                cx,
                &fx,
                if view == CommandId::ViewList {
                    "down"
                } else {
                    "right"
                },
            );
        }
        assert!(
            entry(cx, &fx, &inside(0)).is_none(),
            "{label}: scrolled inside"
        );
        // One wheel inside it, back to its top: the panel or card takes it whole and stops it there.
        let at = entry(cx, &fx, &inside(59))
            .expect("the cursor is drawn")
            .center();
        wheel(
            cx,
            &fx,
            at,
            ScrollDelta::Pixels(point(px(0.), px(100_000.))),
            Modifiers::default(),
        );
        assert!(
            entry(cx, &fx, &inside(0)).is_some(),
            "{label}: wheeled to its top"
        );
        run(cx, &fx, CommandId::TogglePreviewPane);
        assert!(
            entry(cx, &fx, &inside(0)).is_some(),
            "{label}: the resize kept where the wheel put it"
        );
    }
}

/// `scope: "pane"` commands are the window's, acting on the active pane
/// (`file-commands.ts`): Ctrl+A, F2 and Delete work with the keyboard on
/// the pane's own stop or on a navigation button, not only on the list.
#[gpui_kit::test]
fn pane_commands_work_from_the_section_stop_and_a_nav_button(cx: &mut TestAppContext) {
    // Tabs from the list: the sidebar, the section, then Back.
    for place in ["the section stop", "Back"] {
        for command in ["ctrl-a", "f2", "delete"] {
            let fx = fixture(cx, 5, (1100., 700.), |s| s.confirm_delete = true);
            let first = entry(cx, &fx, &name(0)).expect("drawn");
            click(cx, &fx, first.center());
            let p = pane(cx, &fx);
            let target = p.read_with(cx, |p, _| match place {
                "Back" => p.nav_focus(0).clone(),
                _ => p.section_stop().clone(),
            });
            tab_until(cx, &fx, "tab", |w, _| target.is_focused(w));
            let off_list = {
                let p = p.clone();
                with_window(cx, &fx, move |w, cx| {
                    let p = p.read(cx);
                    !p.focus_handle_ref().is_focused(w)
                        && (p.section_stop().is_focused(w) || p.nav_focus(0).is_focused(w))
                })
            };
            assert!(off_list, "{place}: the keyboard is there");
            keys(cx, &fx, command);
            match command {
                "ctrl-a" => assert_eq!(
                    p.read_with(cx, |p, _| p.state.selected_entries().len()),
                    5,
                    "{place}: Ctrl+A selected every entry"
                ),
                "f2" => assert!(
                    p.read_with(cx, |p, _| p.state.edit.is_some()),
                    "{place}: F2 opened the rename"
                ),
                _ => assert!(
                    with_window(cx, &fx, |w, cx| {
                        explorer_gpui::ui::modal::is_open(w, cx)
                    }),
                    "{place}: Delete asked to delete"
                ),
            }
        }
    }
}

/// DV-P1 (`OptionPicker.svelte`): the picker sits where the command palette
/// does, `15vh` scaled by the zoom as the WebView's CSS zoom scales viewport
/// units, and the current option's tag is a padded pill inside its row,
/// white at 20% under the on-accent text while its row is highlighted.
#[gpui_kit::test]
fn the_option_picker_sits_at_the_palettes_offset_with_a_current_pill(cx: &mut TestAppContext) {
    let fx = fixture(cx, 3, (1100., 700.), |s| {
        s.zoom_level = 125.;
        s.thumbnail_size = "large".into();
    });
    run(cx, &fx, CommandId::SetTileSize);
    let dialog = find(cx, &fx, "option-picker").expect("picker");
    let viewport = with_window(cx, &fx, |w, _| f32::from(w.viewport_size().height));
    let want = viewport * explorer_gpui::ui::picker::top_offset(1.25);
    assert!(
        (f32::from(dialog.top()) - want).abs() < 1.5,
        "top {:?}, want {want}",
        dialog.top()
    );
    // "Large" (index 2) is current and highlighted.
    let at = |cx: &mut TestAppContext, id: &'static str| {
        with_window(cx, &fx, move |w, _| {
            w.try_find(gpui_kit::ElementId::from((id, 2usize)))
                .map(|e| e.bounds())
        })
        .expect(id)
    };
    let row = at(cx, "option-picker-item");
    let tag = at(cx, "option-picker-current");
    assert!(row.contains(&tag.origin) && row.contains(&tag.bottom_right()));
    // 2px + 12px line + 2px, at 125%.
    let h = f32::from(tag.size.height);
    assert!((h - 16. * 1.25).abs() < 1.5, "tag height {h}");
    assert!(
        f32::from(tag.size.width) > 12. * 1.25,
        "6px padding each side"
    );
}

/// PIX-1213 (d) (`OptionPicker.svelte` `.search-container`): the header is
/// 16px padding round the ">" prefix's 27px line (18px on the page's 1.5)
/// and a 1px rule, 60px, as the palette's; gpui-component's 32px input box
/// made it 65px and every row 5px lower (picker-list-columns,
/// picker-tile-size).
#[gpui_kit::test]
fn the_option_picker_header_is_as_tall_as_the_webviews(cx: &mut TestAppContext) {
    for zoom in [100_f64, 125.] {
        let fx = fixture(cx, 3, (1100., 700.), move |s| s.zoom_level = zoom);
        run(cx, &fx, CommandId::SetTileSize);
        let dialog = find(cx, &fx, "option-picker").expect("picker");
        let list = find(cx, &fx, "option-picker-list").expect("options");
        let header = f64::from(f32::from(list.top() - dialog.top())) / (zoom / 100.) - 1.;
        assert!(
            (header - 60.).abs() <= 0.7,
            "header {header} design px at {zoom}%"
        );
    }
}

/// PIX-2(j) (`OptionPicker.svelte`): the card is its two 1px borders, the
/// 59px header (16px padding round the ">"'s 27px line) and its 1px rule,
/// and the list's 8px padding round 41px rows (10px padding round 14px on
/// the page's 1.5), every length zoomed unrounded as WebKit lays it out:
/// 3 + 239 x zoom with Tile View: Set Size's four options (parity
/// picker-tile-size 210-547 at 140%, picker-tile-size-zoomed 188-488 at
/// 125%). GPUI rounded each row's padding and line: 335 and 305px.
#[gpui_kit::test]
fn the_option_picker_is_as_tall_as_the_webviews_at_any_zoom(cx: &mut TestAppContext) {
    for zoom in [100_f64, 125., 140.] {
        let fx = fixture(cx, 3, (1100., 900.), move |s| s.zoom_level = zoom);
        run(cx, &fx, CommandId::SetTileSize);
        let dialog = find(cx, &fx, "option-picker").expect("picker");
        let z = (zoom / 100.) as f32;
        let height = f32::from(dialog.size.height);
        let slack = if zoom == 100. { 1. } else { 3.5 };
        assert!(
            (height - (3. + 239. * z)).abs() <= slack,
            "card {height}px at {zoom}% (WebView {})",
            3. + 239. * z
        );
        let rows: Vec<Bounds<Pixels>> = (0..4)
            .map(|i: usize| {
                with_window(cx, &fx, move |w, _| {
                    w.try_find(gpui_kit::ElementId::from(("option-picker-item", i)))
                        .map(|e| e.bounds())
                })
                .expect("row")
            })
            .collect();
        let list = find(cx, &fx, "option-picker-list").expect("options");
        for (i, r) in rows.iter().enumerate() {
            let top = f32::from(r.top() - list.top()) / z;
            assert!(
                (top - (8. + 41. * i as f32)).abs() <= slack / z,
                "row {i} at {top} design px at {zoom}%"
            );
            assert!(
                (r.left() - list.left() - px(8. * z)).abs() <= px(1.),
                "{r:?}"
            );
            assert!(
                (list.right() - r.right() - px(8. * z)).abs() <= px(1.),
                "{r:?}"
            );
        }
        use common::layout::{Axis, Rect, Role};
        let surface = with_window(cx, &fx, |w, cx| {
            w.render_frame(cx);
            let vp = w.viewport_size();
            let content = Rect::new(0., 0., f32::from(vp.width), f32::from(vp.height));
            common::layout::collect(
                w,
                "option picker",
                &["option-picker"],
                content,
                Axis::Y,
                |id| {
                    if id == "option-picker" || id == "option-picker-list" {
                        Some(Role::Clip)
                    } else if id.starts_with("option-picker-item") {
                        Some(Role::Item)
                    } else if id.starts_with("option-picker-current") {
                        Some(Role::Part)
                    } else {
                        None
                    }
                },
            )
        });
        assert!(surface.nodes.len() >= 6, "the picker was observed");
        common::layout::assert_clean(&surface, &format!("option picker at {zoom}%"));
        keys(cx, &fx, "escape");
    }
}

/// DV-P2 (`FileItem.svelte` `.clipboard-badge`): in Details a copied entry
/// carries a 16px badge at the end of its name cell, inside the row, and a
/// cut one carries it too; List and Tiles, whose rows are not
/// `FileItem`, draw none. An entry not on the clipboard has none.
#[gpui_kit::test]
fn details_badges_a_copied_or_cut_entry_and_list_and_tiles_do_not(cx: &mut TestAppContext) {
    let fx = fixture(cx, 5, (1100., 700.), |_| {});
    let copied = s(&fx.root.join(name(1)));
    let other = s(&fx.root.join(name(2)));
    select_name(cx, &fx, &name(1));
    keys(cx, &fx, "ctrl-c");
    run(cx, &fx, CommandId::ViewDetails);
    let badge = find(cx, &fx, format!("clipboard-badge-{copied}")).expect("Details badge");
    let row = find(cx, &fx, entry_id(&fx, &name(1))).expect("row");
    assert!((f32::from(badge.size.width) - 16.).abs() < 0.5);
    assert!((f32::from(badge.size.height) - 16.).abs() < 0.5);
    assert!(row.contains(&badge.origin) && row.contains(&badge.bottom_right()));
    assert!(!drawn(cx, &fx, format!("clipboard-badge-{other}")));
    for view in [CommandId::ViewList, CommandId::ViewTiles] {
        run(cx, &fx, view);
        assert!(
            !drawn(cx, &fx, format!("clipboard-badge-{copied}")),
            "{view:?} draws no badge"
        );
    }
    run(cx, &fx, CommandId::ViewDetails);
    keys(cx, &fx, "ctrl-x");
    assert!(
        drawn(cx, &fx, format!("clipboard-badge-{copied}")),
        "a cut entry keeps the badge"
    );
}

/// L:821 (`html-document-icons.spec`, Material): index.html, about.htm (a
/// link) and UPPER.HTML draw the one web-document glyph in Details, List
/// and Tiles, at least 16px and inside their row; script.js, scene.svg,
/// notes.txt and a folder do not.
#[gpui_kit::test]
fn html_aliases_share_the_web_document_icon_in_every_view(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        |root| {
            for name in [
                "index.html",
                "UPPER.HTML",
                "script.js",
                "scene.svg",
                "notes.txt",
            ] {
                fs::write(root.join(name), "x").unwrap();
            }
            fs::create_dir(root.join("Folder")).unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink(root.join("index.html"), root.join("about.htm")).unwrap();
            #[cfg(not(unix))]
            fs::write(root.join("about.htm"), "x").unwrap();
        },
        (1400., 800.),
        |_| {},
    );
    let icons_in = |cx: &mut TestAppContext, name: &str| -> Vec<(Bounds<Pixels>, Bounds<Pixels>)> {
        let row = SharedString::from(format!("entry-{}", s(&fx.root.join(name))));
        let row_id = gpui_kit::ElementId::from(row);
        let icon_id = gpui_kit::ElementId::from(SharedString::from("icon-html"));
        with_window(cx, &fx, move |w, _| {
            let snaps = gpui_kit::base::test_support::snapshots(w);
            let row_bounds = snaps
                .iter()
                .find(|e| e.path().last() == Some(&row_id))
                .map(|e| e.bounds());
            snaps
                .iter()
                .filter(|e| {
                    e.visible() && e.path().contains(&row_id) && e.path().last() == Some(&icon_id)
                })
                .filter_map(|e| Some((e.bounds(), row_bounds?)))
                .collect()
        })
    };
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        run(cx, &fx, view);
        for name in ["index.html", "about.htm", "UPPER.HTML"] {
            let found = icons_in(cx, name);
            assert_eq!(found.len(), 1, "{view:?} {name}");
            let (icon, row) = found[0];
            assert!(icon.size.width >= px(16.), "{view:?} {name}: {icon:?}");
            assert!(
                icon.left() >= row.left() - px(0.5)
                    && icon.top() >= row.top() - px(0.5)
                    && icon.right() <= row.right() + px(1.)
                    && icon.bottom() <= row.bottom() + px(1.),
                "{view:?} {name}: {icon:?} inside {row:?}"
            );
        }
        for name in ["script.js", "scene.svg", "notes.txt", "Folder"] {
            assert!(icons_in(cx, name).is_empty(), "{view:?} {name}");
        }
    }
}

// ── List entry inset (PIX-1213 a) ─────────────────────────────────────────

/// `.list-entry { gap: 8px; padding: 4px 8px }` with a 3px selection border
/// and a 16px `.list-icon` (`ListView.svelte`): the icon box is 16px wide,
/// starts 11px inside the entry, and the name follows it by 8px. Details'
/// 22px box and 10px gap made List names sit 11px right of the WebView's.
#[gpui_kit::test]
fn list_entry_icon_and_name_sit_where_the_webview_puts_them(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        |root| {
            // Not empty: an empty folder's icon is a dimmed `ghost-` one.
            fs::create_dir(root.join("Folder")).unwrap();
            fs::write(root.join("Folder").join("a.txt"), "x").unwrap();
            fs::write(root.join("notes.txt"), "x").unwrap();
        },
        (1400., 800.),
        |s| s.folder_peek = false,
    );
    run(cx, &fx, CommandId::ViewList);
    for name in ["Folder", "notes.txt"] {
        let row = find(cx, &fx, entry_id(&fx, name)).expect("row");
        let icon = find(cx, &fx, format!("icon-{}", s(&fx.root.join(name)))).expect("icon");
        let text = with_window(cx, &fx, |w, _| {
            gpui_kit::base::test_support::texts(w)
                .iter()
                .find(|t| t.text() == name)
                .map(|t| t.bounds())
        })
        .expect("name");
        let near = |a: Pixels, b: f32, what: &str| {
            assert!(
                (f32::from(a) - b).abs() <= 0.5,
                "{name}: {what} {a:?} != {b}"
            );
        };
        near(icon.size.width, 16., "icon box width");
        near(icon.left() - row.left(), 11., "icon inset");
        near(text.left() - icon.right(), 8., "icon-to-name gap");
    }
}

// ── Menu placement under zoom (LB:context-menu-zoom-placement) ────────────

fn tiles_at(cx: &mut TestAppContext, zoom: f64, (w, h): (f32, f32)) -> Fixture {
    fixture_with(
        cx,
        |root| {
            fs::create_dir(root.join("sub")).unwrap();
            fs::write(root.join(name(0)), "x").unwrap();
        },
        (w, h),
        move |s| {
            s.view_mode = "tiles".into();
            s.thumbnail_size = "medium".into();
            s.zoom_level = zoom;
            s.folder_peek = false;
        },
    )
}

fn menu_box(cx: &mut TestAppContext, fx: &Fixture) -> Bounds<Pixels> {
    find(cx, fx, "popup-menu").expect("the menu is open")
}

fn near_px(a: Pixels, b: f32, tolerance: f32) -> bool {
    (f32::from(a) - b).abs() <= tolerance
}

/// `context-menu-zoom-placement.spec.ts` (and `zoom-positioning.spec.ts`'s
/// file-menu cases): in Tiles at Medium, at 120% and 80% zoom and the 100%
/// control, the menu's corner is the pointer; near the bottom-right corner
/// at 120% it is kept exactly 12px inside both edges.
#[gpui_kit::test]
fn the_menu_opens_at_the_pointer_and_keeps_12px_from_the_edges_at_zoom(cx: &mut TestAppContext) {
    for zoom in [120., 80., 100.] {
        let fx = tiles_at(cx, zoom, (1280., 720.));
        let list = list_box(cx, &fx);
        let at = point(px(640.), list.top() + px(60.));
        right_click_at(cx, &fx, at);
        let menu = menu_box(cx, &fx);
        assert!(
            near_px(menu.left(), 640., 2.) && near_px(menu.top(), f32::from(at.y), 2.),
            "{zoom}%: {menu:?} at {at:?}"
        );
        keys(cx, &fx, "escape");
        assert!(find(cx, &fx, "popup-menu").is_none(), "{zoom}%: closed");
        if zoom == 120. {
            let window = with_window(cx, &fx, |w, _| w.viewport_size());
            let at = point(list.right() - px(4.), list.bottom() - px(4.));
            right_click_at(cx, &fx, at);
            let menu = menu_box(cx, &fx);
            assert!(
                near_px(window.width - menu.right(), 12., 2.)
                    && near_px(window.height - menu.bottom(), 12., 2.),
                "clamped 12px inside {window:?}: {menu:?}"
            );
            keys(cx, &fx, "escape");
        }
    }
}

/// `context-menu-zoom-placement.spec.ts` "submenus flip left exactly when
/// they would overflow": at 120% the edge is `width - 8*zoom - menuWidth -
/// 200*zoom`; 60px left of it the View submenus open right of their row,
/// 60px right of it they open on its left. Upward (`flip-up`) is the same
/// rule with a 280px allowance: the List submenu opens upward from a menu
/// whose bottom plus 280*zoom passes the window, even where it would fit
/// below.
#[gpui_kit::test]
fn submenus_flip_on_the_webviews_allowance_at_zoom(cx: &mut TestAppContext) {
    let zoom = 1.2f32;
    let fx = tiles_at(cx, 120., (1400., 1100.));
    let window = with_window(cx, &fx, |w, _| w.viewport_size());
    let list = list_box(cx, &fx);
    let y = list.top() + px(30.);
    // The background of the Tiles grid: right of and below its two tiles.
    let probe = point(list.left() + px(400.), list.bottom() - px(560.));
    right_click_at(cx, &fx, probe);
    let menu = menu_box(cx, &fx);
    let (width, height) = (f32::from(menu.size.width), f32::from(menu.size.height));
    keys(cx, &fx, "escape");
    let edge = f32::from(window.width) - 8. * zoom - width - 200. * zoom;
    let list_row = |cx: &mut TestAppContext| {
        let ix = row_of(cx, &fx, "popup-menu", "List");
        with_window(cx, &fx, |w, _| w.within("popup-menu").find(ix).bounds())
    };
    for (offset, flips) in [(-60., false), (60., true)] {
        let at = point(px((edge + offset).round()), list.bottom() - px(560.));
        right_click_at(cx, &fx, at);
        let menu = menu_box(cx, &fx);
        assert!(
            near_px(menu.left(), f32::from(at.x), 2.),
            "{menu:?} at {at:?}"
        );
        hover_row(cx, &fx, "List");
        let row = list_row(cx);
        let sub = find(cx, &fx, "list-submenu").expect("the List submenu");
        if flips {
            assert!(
                near_px(sub.right(), f32::from(row.left()), 1.),
                "+60: flipped left of its row: {sub:?} row {row:?}"
            );
        } else {
            assert!(
                near_px(sub.left(), f32::from(row.right()), 1.),
                "-60: right of its row: {sub:?} row {row:?}"
            );
        }
        assert!(sub.top() < row.top(), "opens downward from its row");
        keys(cx, &fx, "escape");
        keys(cx, &fx, "escape");
        assert!(find(cx, &fx, "popup-menu").is_none());
    }
    // Low enough that menu bottom + 280*zoom passes the window, high
    // enough that the submenu would still fit below its row.
    // The menu's height follows the platform's text metrics, so the row
    // is placed from it: its bottom 20px past the flip-up threshold.
    let flip_bottom = f32::from(window.height) - 8. * zoom - 280. * zoom + 20.;
    let at = point(list.left() + px(400.), px(flip_bottom - height));
    right_click_at(cx, &fx, at);
    let menu = menu_box(cx, &fx);
    assert!(
        f32::from(menu.bottom()) + 280. * zoom > f32::from(window.height) - 8. * zoom,
        "the case is a flip-up: {menu:?} in {window:?}"
    );
    hover_row(cx, &fx, "List");
    let row = list_row(cx);
    let sub = find(cx, &fx, "list-submenu").expect("the List submenu");
    assert!(
        row.top() + sub.size.height < window.height,
        "it would fit below: {sub:?}"
    );
    assert!(
        near_px(sub.bottom(), f32::from(row.bottom()) + 6. * zoom, 1.5),
        "flip-up: its bottom 6px below its row's: {sub:?} row {row:?}"
    );
    keys(cx, &fx, "escape");
    keys(cx, &fx, "escape");
    // High up, it opens downward as before.
    right_click_at(cx, &fx, point(list.left() + px(400.), y));
    hover_row(cx, &fx, "List");
    let row = list_row(cx);
    let sub = find(cx, &fx, "list-submenu").expect("the List submenu");
    assert!(
        near_px(sub.top(), f32::from(row.top()) - 6. * zoom, 1.5),
        "downward: its top 6px above its row's: {sub:?} row {row:?}"
    );
}

/// PIX-2(n): `.submenu { min-width: 120px }`: the Columns and Icon Size
/// submenus are as wide as the WebView's (1064..1208, 144px, at 120% in
/// context-menu-submenu-flip), not the 200px the shell drew; wider content
/// widens them. Their rows hold the layout invariants.
#[gpui_kit::test]
fn the_view_submenus_are_as_narrow_as_the_webviews(cx: &mut TestAppContext) {
    for (zoom, want) in [(100f32, 120f32), (120., 144.)] {
        let fx = tiles_at(cx, zoom as f64, (1400., 1100.));
        let list = list_box(cx, &fx);
        for (row, id) in [("List", "list-submenu"), ("Tiles", "tiles-submenu")] {
            right_click_at(
                cx,
                &fx,
                point(list.left() + px(400.), list.top() + px(200.)),
            );
            hover_row(cx, &fx, row);
            let sub = find(cx, &fx, id).unwrap_or_else(|| panic!("the {row} submenu"));
            // Icon Size's checked row is wider than 120px in the test
            // text system's metrics, so its content sets its width.
            let fits = match row {
                "List" => near_px(sub.size.width, want, 1.),
                _ => f32::from(sub.size.width) < 200. * zoom / 100. - 1.,
            };
            assert!(fits, "{zoom}%: {id} {want}px wide: {sub:?}");
            let surface = with_window(cx, &fx, |w, _| {
                use common::layout::{self, Axis, Rect, Role};
                let b = Rect::of(sub);
                let inset = (5. * zoom / 100.).floor();
                let content = Rect::new(b.x0 + inset, b.y0 + inset, b.x1 - inset, b.y1 - inset);
                layout::collect(w, id, &[id], content, Axis::Y, |id| {
                    id.starts_with("submenu-item").then_some(Role::Item)
                })
            });
            common::layout::assert_clean(&surface, &format!("{id} at {zoom}%"));
            keys(cx, &fx, "escape");
            keys(cx, &fx, "escape");
        }
    }
}

/// NV2-P1: a View row that opens a submenu ends as `ContextMenu.svelte`
/// draws it, the check (when checked) and then the 8px `.submenu-arrow`
/// (`margin-left: auto` on both, but the label's `flex: 1` takes the free
/// space, so they sit one 12px row gap apart), the arrow 14px inside the
/// row's right edge. Before, the arrow was a text hint drawn ahead of the
/// check. The menu's rows hold the layout invariants at 100% and 120%.
#[gpui_kit::test]
fn a_submenu_rows_check_comes_before_its_arrow(cx: &mut TestAppContext) {
    let fx = tiles_at(cx, 100., (1400., 1100.));
    for zoom in [100f32, 120.] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        settle(cx, &fx);
        let list = list_box(cx, &fx);
        right_click_at(
            cx,
            &fx,
            point(list.left() + px(400.), list.top() + px(200.)),
        );
        let z = zoom / 100.;
        let part = |cx: &mut TestAppContext, name: &'static str, ix: usize| {
            let id = gpui_kit::ElementId::NamedInteger(name.into(), ix as u64);
            with_window(cx, &fx, |w, _| {
                w.within("popup-menu").try_find(id).map(|e| e.bounds())
            })
        };
        let row = |cx: &mut TestAppContext, ix: usize| {
            with_window(cx, &fx, |w, _| w.within("popup-menu").find(ix).bounds())
        };
        // Tiles: checked, opens Icon Size.
        let tiles = row_of(cx, &fx, "popup-menu", "Tiles");
        let (bounds, check, arrow) = (
            row(cx, tiles),
            part(cx, "menu-check", tiles).expect("Tiles is checked"),
            part(cx, "menu-submenu-arrow", tiles).expect("Tiles opens a submenu"),
        );
        assert!(
            near_px(arrow.left(), f32::from(check.right()) + 12. * z, 1.),
            "{zoom}%: check, then the arrow 12px on: {check:?} {arrow:?}"
        );
        assert!(
            near_px(arrow.right(), f32::from(bounds.right()) - 14. * z, 1.),
            "{zoom}%: the arrow ends the row, 14px in: {arrow:?} in {bounds:?}"
        );
        assert!(
            near_px(arrow.size.width, 8. * z, 1.),
            "{zoom}%: 8px: {arrow:?}"
        );
        assert!(
            near_px(arrow.center().y, f32::from(bounds.center().y), 1.),
            "{zoom}%: centred in its row: {arrow:?} in {bounds:?}"
        );
        // List: unchecked, opens Columns; the arrow keeps the row's end.
        let list_ix = row_of(cx, &fx, "popup-menu", "List");
        let (bounds, arrow) = (
            row(cx, list_ix),
            part(cx, "menu-submenu-arrow", list_ix).expect("List opens a submenu"),
        );
        assert!(
            part(cx, "menu-check", list_ix).is_none(),
            "List is not checked"
        );
        assert!(
            near_px(arrow.right(), f32::from(bounds.right()) - 14. * z, 1.),
            "{zoom}%: {arrow:?} in {bounds:?}"
        );
        // A row with no submenu draws no arrow.
        let details = row_of(cx, &fx, "popup-menu", "Details");
        assert!(part(cx, "menu-submenu-arrow", details).is_none());
        let surface = with_window(cx, &fx, |w, _| {
            use common::layout::{self, Axis, Rect, Role};
            let menu = Rect::of(w.find("popup-menu").bounds());
            let inset = (5. * z).floor();
            let content = Rect::new(
                menu.x0 + inset,
                menu.y0 + inset,
                menu.x1 - inset,
                menu.y1 - inset,
            );
            layout::collect(w, "file menu", &["popup-menu"], content, Axis::Y, |id| {
                if id.parse::<usize>().is_ok() {
                    Some(Role::Item)
                } else if id.starts_with("menu-") {
                    Some(Role::Part)
                } else {
                    None
                }
            })
        });
        common::layout::assert_clean(&surface, &format!("file menu at {zoom}%"));
        keys(cx, &fx, "escape");
    }
}

/// The `context-menu-submenu-flip` scene (`scripts/parity/scenes.py`)
/// right-clicks the Tiles background at (1200, 520) in a 1600x1000 window
/// at 120%, moves onto the Details row at (1300, 761) and then onto the
/// List row's middle at (1300, 802), whose Columns submenu opens flipped
/// left and up (NV2-P1). The menu opens with its corner on the pointer
/// (its 393px fit above the 12px bottom margin), so these heights hold
/// whatever the folder lists. Measured here: the List row spans y
/// 781.5..822.5, Details the 41px above it, x 1208..1456.
#[gpui_kit::test]
fn the_submenu_flip_scenes_hover_lands_on_the_list_row(cx: &mut TestAppContext) {
    let fx = tiles_at(cx, 120., (1600., 1000.));
    right_click_at(cx, &fx, point(px(1200.), px(520.)));
    let row = |cx: &mut TestAppContext, label: &str| {
        let ix = row_of(cx, &fx, "popup-menu", label);
        with_window(cx, &fx, |w, _| w.within("popup-menu").find(ix).bounds())
    };
    let (details, list_row) = (row(cx, "Details"), row(cx, "List"));
    let (first, hover) = (point(px(1300.), px(761.)), point(px(1300.), px(802.)));
    assert!(details.contains(&first), "{first:?} on Details {details:?}");
    assert!(
        list_row.contains(&hover),
        "the scene's hover {hover:?} is on the List row {list_row:?}"
    );
    let center = list_row.center();
    assert!(
        (center.y - hover.y).abs() <= px(2.),
        "in the row's middle, 20px from either edge: {list_row:?}"
    );
    for at in [first, hover] {
        with_window(cx, &fx, |w, cx| {
            w.dispatch_event(
                gpui_kit::MouseMoveEvent {
                    position: at,
                    pressed_button: None,
                    modifiers: Modifiers::default(),
                }
                .to_platform_input(),
                cx,
            )
        });
        settle(cx, &fx);
    }
    let sub = find(cx, &fx, "list-submenu").expect("the List submenu opens");
    assert!(
        sub.right() <= list_row.left() + px(1.),
        "flipped left: {sub:?} {list_row:?}"
    );
    assert!(
        near_px(sub.bottom(), f32::from(list_row.bottom()) + 6. * 1.2, 1.5),
        "flipped up, its bottom 6px below the row's: {sub:?} {list_row:?}"
    );
}

/// The caret's quads inside `inside`: thin and at least a line tall.
fn caret_quads(cx: &mut TestAppContext, fx: &Fixture, inside: Bounds<Pixels>) -> usize {
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    quads
        .iter()
        .filter(|q| {
            let (x, y) = (q.bounds.origin.x.0 / scale, q.bounds.origin.y.0 / scale);
            let (w, h) = (
                q.bounds.size.width.0 / scale,
                q.bounds.size.height.0 / scale,
            );
            w > 0.0
                && w <= 3.0
                && h >= 12.0
                && inside.contains(&point(px(x), px(y)))
                && inside.contains(&point(px(x + w), px(y + h - 0.5)))
        })
        .count()
}

/// TXT-R5: a focused field draws its caret only while its window is active:
/// deactivation blurs the input, whose blur stops the blink
/// (`InputBaseState::on_blur`), and `show_cursor` needs an active window.
/// GPUI's Wayland window is active only while it holds the seat's keyboard
/// focus (gpui-pre-linux `wl_keyboard` Enter/Leave), which the parity cage
/// withdraws each time a `wtype` call's virtual keyboard goes away, so
/// every capture after typing showed no caret: the window was inactive,
/// not the blink between two phases. The rename stays open meanwhile, and
/// the caret is back as soon as the window is active again.
#[gpui_kit::test]
fn a_focused_rename_draws_its_caret_only_in_an_active_window(cx: &mut TestAppContext) {
    let fx = crest_fixture(cx, 140.);
    // A steady caret, so the blink's phase cannot hide it (the test
    // executor runs the blink's timers while it settles).
    cx.update(|cx| {
        gpui_kit::base::Theme::global_mut(cx).cursor_blink =
            gpui_kit::base::input::CursorBlink::steady();
    });
    run(cx, &fx, CommandId::ViewTiles);
    select_name(cx, &fx, "hylian-crest.png");
    keys(cx, &fx, "f2");
    type_text(cx, &fx, "crest");
    let box_ = find(cx, &fx, "rename-editor").expect("the box");
    assert_eq!(caret_quads(cx, &fx, box_), 1, "active: one caret");
    gpui_kit::VisualTestContext::from_window(fx.handle, cx).deactivate_window();
    settle(cx, &fx);
    assert!(
        find(cx, &fx, "rename-editor").is_some(),
        "the rename stays open while the window is away"
    );
    assert_eq!(caret_quads(cx, &fx, box_), 0, "inactive: no caret");
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    settle(cx, &fx);
    assert_eq!(caret_quads(cx, &fx, box_), 1, "active again: the caret");
}

/// NV2-P2: the `context-menu-submenu-flip` scene's input as the cage
/// delivers it to the release build. The view is switched by keys (the
/// palette, through wtype), after which the compositor drops the seat's
/// keyboard and the window goes inactive (GPUI's Wayland activity is its
/// keyboard focus); each `parityctl pointer` call is its own virtual
/// pointer, so the right-click's pointer leaves the window when that call
/// ends and the next call's pointer enters it afresh. Small tiles (the
/// scene's default) at 120% in a 1600x1000 window. The hover still lands
/// on List and opens its submenu: the menu's geometry, a stale first move
/// and the window's activity do not move the hover a row down.
#[gpui_kit::test]
fn the_submenu_flip_scenes_hover_survives_the_cages_device_churn(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        |root| {
            fs::create_dir(root.join("sub")).unwrap();
            fs::write(root.join(name(0)), "x").unwrap();
        },
        (1600., 1000.),
        |s| {
            s.zoom_level = 120.;
            s.folder_peek = false;
        },
    );
    run(cx, &fx, CommandId::ViewTiles);
    keys(cx, &fx, "escape");
    gpui_kit::VisualTestContext::from_window(fx.handle, cx).deactivate_window();
    settle(cx, &fx);
    let send = |cx: &mut TestAppContext, event: gpui_kit::PlatformInput| {
        with_window(cx, &fx, |w, cx| {
            w.dispatch_event(event, cx);
        });
        settle(cx, &fx);
    };
    let moved = |at: Point<Pixels>| {
        gpui_kit::MouseMoveEvent {
            position: at,
            pressed_button: None,
            modifiers: Modifiers::default(),
        }
        .to_platform_input()
    };
    let corner = point(px(1200.), px(520.));
    send(cx, moved(corner));
    send(
        cx,
        gpui_kit::MouseDownEvent {
            button: gpui_kit::MouseButton::Right,
            position: corner,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    send(
        cx,
        gpui_kit::MouseUpEvent {
            button: gpui_kit::MouseButton::Right,
            position: corner,
            modifiers: Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input(),
    );
    assert!(find(cx, &fx, "popup-menu").is_some(), "the menu opens");
    send(
        cx,
        gpui_kit::MouseExitEvent {
            position: corner,
            pressed_button: None,
            modifiers: Modifiers::default(),
        }
        .to_platform_input(),
    );
    let ix = row_of(cx, &fx, "popup-menu", "List");
    let list_row = with_window(cx, &fx, |w, _| w.within("popup-menu").find(ix).bounds());
    let (first, hover) = (point(px(1300.), px(761.)), point(px(1300.), px(802.)));
    assert!(list_row.contains(&hover), "{hover:?} on List {list_row:?}");
    send(cx, moved(first));
    send(cx, moved(hover));
    assert!(
        find(cx, &fx, "list-submenu").is_some(),
        "the List submenu opens under the pointer at {hover:?}"
    );
}

/// `tab-switch-retained.spec.ts` (#1173, L:1173): switching away from a
/// tab scrolled deep into a large Details listing and back, three times,
/// keeps its pane (the same view, not rebuilt), its scroll offset (the same
/// rows drawn where they were) and its listing (no scan asked for again).
/// The hidden tab keeps no keyboard: after Ctrl+Tab, type-ahead selects in
/// the shown tab.
#[gpui_kit::test]
fn switching_tabs_keeps_the_rows_scroll_and_listing_of_a_tab(cx: &mut TestAppContext) {
    let fx = fixture_with(
        cx,
        |root| {
            fs::create_dir(root.join("zz-other")).unwrap();
            fs::write(root.join("zz-other/alpha.txt"), "x").unwrap();
            fs::write(root.join("zz-other/only.txt"), "x").unwrap();
            for i in 0..2000 {
                fs::write(root.join(name(i)), "x").unwrap();
            }
        },
        (1100., 700.),
        |_| {},
    );
    wheel_px(cx, &fx, 0., 12_000.);
    let first_tab = pane(cx, &fx);
    // From the list's own corner: a second tab brings the tab strip in
    // (macOS keeps a lone tab in its native title bar), which moves the
    // whole list down.
    let drawn = |cx: &mut TestAppContext| -> Vec<(usize, Bounds<Pixels>)> {
        let corner = list_box(cx, &fx).origin;
        (0..2000)
            .filter_map(|i| {
                entry(cx, &fx, &name(i)).map(|b| {
                    (
                        i,
                        Bounds {
                            origin: b.origin - corner,
                            ..b
                        },
                    )
                })
            })
            .collect()
    };
    let before = drawn(cx);
    assert!(
        before.first().is_some_and(|(i, _)| *i > 100),
        "scrolled deep: {:?}",
        before.first()
    );
    let loads = first_tab.read_with(cx, |p, _| p.state.loads_requested());
    keys(cx, &fx, "ctrl-t");
    cx.dispatch_action(
        fx.handle,
        explorer_gpui::ui::workspace::NavigateTo(s(&fx.root.join("zz-other"))),
    );
    settle(cx, &fx);
    for round in 0..3 {
        keys(cx, &fx, "ctrl-shift-tab");
        assert_eq!(
            pane(cx, &fx).entity_id(),
            first_tab.entity_id(),
            "round {round}: the same pane"
        );
        // On macOS a lone tab sits in the native title bar and the second
        // one brings the tab strip, so the list is shorter: the same rows,
        // where they were, fewer at its bottom.
        let after = drawn(cx);
        if cfg!(target_os = "macos") {
            assert!(
                !after.is_empty() && before.starts_with(&after),
                "round {round}: the same rows, where they were: {after:?}"
            );
        } else {
            assert_eq!(
                after, before,
                "round {round}: the same rows, where they were"
            );
        }
        keys(cx, &fx, "ctrl-tab");
    }
    assert_eq!(
        first_tab.read_with(cx, |p, _| p.state.loads_requested()),
        loads,
        "no scan asked for again"
    );
    // The keyboard follows the shown tab, not the hidden one.
    let other = pane(cx, &fx);
    assert_ne!(other.entity_id(), first_tab.entity_id());
    keys(cx, &fx, "ctrl-shift-tab");
    let target = before[3].0;
    with_window(cx, &fx, |w, cx| w.click(entry_id(&fx, &name(target)), cx));
    settle(cx, &fx);
    keys(cx, &fx, "ctrl-tab");
    keys(cx, &fx, "o");
    let shown = other.read_with(cx, |p, _| {
        p.state
            .selected_entries()
            .into_iter()
            .map(|(p, _)| p)
            .collect::<Vec<_>>()
    });
    assert_eq!(shown, [s(&fx.root.join("zz-other/only.txt"))]);
    let hidden = first_tab.read_with(cx, |p, _| p.state.cursor());
    assert_eq!(hidden, Some(target + 1), "the hidden tab kept its row");
}

/// Batch TEXT: a tile name breaks where its drawn text runs out of room.
/// The label is a `<div>`, so its 13px text (unrounded) takes the body's
/// letter spacing; measured at the rounded size without it, a word that
/// fits on the first drawn line moved to the second. The test font is
/// monospaced, so a drawn line's advance is its width over its glyphs.
#[gpui_kit::test]
fn a_tile_name_breaks_where_its_drawn_text_runs_out_of_room(cx: &mut TestAppContext) {
    let names: Vec<String> = (1..=16)
        .map(|n| format!("{} zz.txt", "x".repeat(n)))
        .collect();
    let mut bad = Vec::new();
    let mut checked = 0;
    for (zoom, size) in [67f64, 90., 100., 110., 125., 140., 150., 175.]
        .into_iter()
        .flat_map(|z| ["small", "medium", "large"].map(|s| (z, s)))
    {
        let files = names.clone();
        let fx = fixture_with(
            cx,
            move |root| {
                for f in &files {
                    fs::write(root.join(f), "x").unwrap();
                }
            },
            (1100., 900.),
            move |s| {
                s.zoom_level = zoom;
                s.view_mode = "tiles".into();
                s.thumbnail_size = size.into();
                s.folder_peek = false;
            },
        );
        for n in &names {
            let path = s(&fx.root.join(n));
            let scope = format!("tile-name-{path}");
            // Tiles below the fold are not built.
            let Some(label) = with_window(cx, &fx, |w, _| {
                w.find_all(gpui_kit::ElementId::from(SharedString::from(scope.clone())))
                    .first()
                    .map(|b| b.bounds())
            }) else {
                continue;
            };
            let want = gpui_kit::ElementId::from(SharedString::from(scope));
            let mut lines: Vec<(String, Bounds<Pixels>)> = with_window(cx, &fx, |w, _| {
                gpui_kit::base::test_support::texts(w)
                    .into_iter()
                    .filter(|t| t.visible() && t.path().contains(&want))
                    .map(|t| (t.text().to_string(), t.bounds()))
                    .collect()
            });
            lines.sort_by(|a, b| a.1.top().partial_cmp(&b.1.top()).unwrap());
            let [(first, drawn), (second, _), ..] = lines.as_slice() else {
                continue;
            };
            checked += 1;
            // The test font draws every glyph 0.6em wide; the body's
            // tracking adds -0.14px, both at the zoom.
            let z = zoom as f32 / 100.;
            let advance = 0.6 * 13. * z - 0.14 * z;
            let room = f32::from(label.size.width);
            let width = advance * first.chars().count() as f32;
            assert!(
                (f32::from(drawn.size.width) - width).abs() < 1.,
                "{size} {zoom}%: {first:?} draws {drawn:?}, not {width}px"
            );
            // Measured in WebKit's fractional content box (padding
            // unrounded, PIX-2(s)); the drawn box snaps to whole pixels, so
            // a line may overhang it by less than half a pixel, unclipped.
            if width > room + 0.5 {
                bad.push(format!(
                    "{size} {zoom}%: {first:?} draws {width}px in a {room}px label"
                ));
            }
            // A word moves whole unless it is wider than a line, when it
            // breaks between characters (`domain::tile_label`).
            let word = second.split(' ').next().unwrap_or_default();
            let whole = n[first.len()..].starts_with(' ');
            let take = if whole && advance * word.chars().count() as f32 <= room {
                1 + word.chars().count()
            } else {
                1
            };
            let with_word = width + advance * take as f32;
            // The label lays out in the width its rounded insets leave,
            // up to half a pixel inside the box it draws in.
            if !first.ends_with('…') && with_word <= room - 0.5 {
                bad.push(format!(
                    "{size} {zoom}%: {first:?} + {word:?} draws {with_word}px in a {room}px label"
                ));
            }
        }
    }
    assert!(checked > 40, "names wrapped: {checked}");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The user's name (USER-1): at Small tiles and 140% it wraps after
/// "1680x" in the WebView and here.
#[cfg(target_os = "linux")]
const MIRRORS: &str = "WS___Curved_Mirrors__1680x1050_by_beanhugger.jpg";

/// A test app on the real (cosmic-text) shaper with the embedded Inter
/// only, so a name wraps where the Linux app wraps it (the default test
/// text system gives every glyph one width).
#[cfg(target_os = "linux")]
fn real_text_cx() -> TestAppContext {
    let platform = Arc::new(gpui_wgpu::CosmicTextSystem::new_without_system_fonts(
        "Inter",
    ));
    TestAppContext::build_with_text_system(gpui_kit::TestDispatcher::new(0), None, platform)
}

/// Exactly one frame, with nothing settled first: what the platform draws
/// for the window's next frame.
#[cfg(target_os = "linux")]
fn one_frame(cx: &mut TestAppContext, fx: &Fixture) {
    with_window(cx, fx, |w, cx| w.render_frame(cx));
}

/// USER-1 (the user's recording, Tiles, Small, 140%): renaming
/// `MIRRORS`, the rename box is the WebView's height for its two drawn
/// rows (`autoSizeRename`: 43px at 140%) on every frame, from the first
/// it draws: opened, across caret blinks (the window active and not), with
/// the pointer resting below the box and moving a pixel there, and opened
/// again. It drew a row taller for the half second up to the first blink:
/// the off-screen host laid the field out at its own width and size first,
/// and the box read that wrap's row count.
#[cfg(target_os = "linux")]
#[test]
fn a_tiles_rename_box_is_its_drawn_rows_tall_on_every_frame() {
    use explorer_gpui::domain::naming::tile_rename_box_height;
    let cx = &mut real_text_cx();
    let fx = fixture_with(
        cx,
        |root| {
            for n in ["Abstract_by_Zniursic.jpg", MIRRORS, "zz-pine.png"] {
                fs::write(root.join(n), "x").unwrap();
            }
        },
        (1100., 640.),
        |s| {
            s.zoom_level = 140.;
            s.thumbnail_size = "small".into();
        },
    );
    run(cx, &fx, CommandId::ViewTiles);
    let want_lines = vec!["WS___Curved_Mirrors__1680x", "1050_by_beanhugger.jpg"];
    let want_h = tile_rename_box_height(2, 1.4) * 1.4;
    let mut bad = Vec::new();
    let mut check = |cx: &mut TestAppContext, label: &str| {
        let Some(b) = find(cx, &fx, "rename-editor") else {
            return;
        };
        let p = pane(cx, &fx);
        let lines = edit_lines(cx, &p);
        let h = f32::from(b.size.height);
        if lines != want_lines || (h - want_h).abs() > 0.5 {
            bad.push(format!("{label}: {h}px (want {want_h}) for {lines:?}"));
        }
    };
    for open in 0..3 {
        select_name(cx, &fx, MIRRORS);
        with_window(cx, &fx, |w, cx| {
            let key = gpui_kit::Keystroke::parse_with_os("f2", cx.platform_info().os).unwrap();
            w.dispatch_keystroke(key, cx);
        });
        // What the window shows once the key's effects are flushed: it
        // draws only when something dirties it, as on the platform.
        cx.run_until_parked();
        check(cx, &format!("open {open}, after the key"));
        for f in 0..4 {
            one_frame(cx, &fx);
            check(cx, &format!("open {open}, frame {f}"));
        }
        assert!(
            find(cx, &fx, "rename-editor").is_some(),
            "open {open}: the box draws"
        );
        let box_ = find(cx, &fx, "rename-editor").expect("the box");
        for i in 0..3 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(510));
            cx.run_until_parked();
            one_frame(cx, &fx);
            check(cx, &format!("open {open}, blink {i}"));
        }
        let below = point(box_.center().x, box_.bottom() + px(12.));
        for (n, at) in [below, point(below.x, below.y + px(1.))]
            .into_iter()
            .enumerate()
        {
            gpui_kit::VisualTestContext::from_window(fx.handle, cx).simulate_mouse_move(
                at,
                None,
                Modifiers::none(),
            );
            one_frame(cx, &fx);
            check(cx, &format!("open {open}, pointer {n}"));
            for i in 0..2 {
                cx.executor()
                    .advance_clock(std::time::Duration::from_millis(510));
                cx.run_until_parked();
                one_frame(cx, &fx);
                check(cx, &format!("open {open}, pointer {n}, blink {i}"));
            }
        }
        keys(cx, &fx, "escape");
    }
    // An inactive window stops the caret; the box keeps its height.
    select_name(cx, &fx, MIRRORS);
    keys(cx, &fx, "f2");
    gpui_kit::VisualTestContext::from_window(fx.handle, cx).deactivate_window();
    for i in 0..3 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(510));
        cx.run_until_parked();
        one_frame(cx, &fx);
        check(cx, &format!("inactive, blink {i}"));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// USER-1's check in Details and List: their one-line rename box has the
/// same bounds, and its text starts in the same place, on every frame from
/// the one the key leaves on screen, across caret blinks and a pointer
/// resting below it, for a name that fits and one wider than the widest
/// box (scrolled to its caret).
#[cfg(target_os = "linux")]
#[test]
fn a_details_or_list_rename_box_holds_still_on_every_frame() {
    let mut bad = Vec::new();
    for view in [CommandId::ViewDetails, CommandId::ViewList] {
        for name in [MIRRORS.to_string(), format!("a-{LONG_NAME}")] {
            let cx = &mut real_text_cx();
            let fx = fixture_with(
                cx,
                |root| {
                    for n in [name.as_str(), "zz-pine.png"] {
                        fs::write(root.join(n), "x").unwrap();
                    }
                },
                (1100., 640.),
                |s| s.zoom_level = 140.,
            );
            run(cx, &fx, view);
            select_name(cx, &fx, &name);
            with_window(cx, &fx, |w, cx| {
                let key = gpui_kit::Keystroke::parse_with_os("f2", cx.platform_info().os).unwrap();
                w.dispatch_keystroke(key, cx);
            });
            cx.run_until_parked();
            let p = pane(cx, &fx);
            let seen = |cx: &mut TestAppContext| {
                let b = find(cx, &fx, "rename-editor").expect("the box");
                let start = p
                    .read_with(cx, |p, cx| p.edit_text_start(cx))
                    .expect("laid out");
                (b, start.origin)
            };
            let first = seen(cx);
            let mut frames = Vec::new();
            for _ in 0..2 {
                one_frame(cx, &fx);
                frames.push(seen(cx));
            }
            for _ in 0..3 {
                cx.executor()
                    .advance_clock(std::time::Duration::from_millis(510));
                cx.run_until_parked();
                one_frame(cx, &fx);
                frames.push(seen(cx));
            }
            gpui_kit::VisualTestContext::from_window(fx.handle, cx).simulate_mouse_move(
                point(first.0.center().x, first.0.bottom() + px(12.)),
                None,
                Modifiers::none(),
            );
            one_frame(cx, &fx);
            frames.push(seen(cx));
            if let Some(f) = frames.iter().find(|f| **f != first) {
                bad.push(format!("{view:?} {name}: {first:?}, then {f:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The first `n` entries' boxes as the last frame drew them, and how many
/// sit in the first row (the Tiles grid's columns).
fn tile_grid(w: &gpui_kit::Window, fx: &Fixture, n: usize) -> (Vec<Bounds<Pixels>>, usize) {
    let boxes: Vec<_> = (0..n)
        .filter_map(|i| w.try_find(entry_id(fx, &name(i))).map(|e| e.bounds()))
        .collect();
    let columns = boxes.iter().filter(|b| b.top() == boxes[0].top()).count();
    (boxes, columns)
}

/// USER-2 (the user's recording, Tiles, Small, 140%): a new tab's first
/// frame lays its entries out where its settled frames do, and the Tiles
/// grid is the tab's it opened from (tile width, columns), before the tab
/// has measured its list. It drew one frame at the build's placeholder
/// 800x600 list (in Tiles fewer, wider columns), then what it measured.
/// Details and List too (List's columns hold as many rows as its height
/// fits).
#[gpui_kit::test]
fn a_new_tabs_first_frame_lays_its_entries_out_as_it_settles(cx: &mut TestAppContext) {
    let mut bad = Vec::new();
    let views = [
        CommandId::ViewTiles,
        CommandId::ViewList,
        CommandId::ViewDetails,
    ];
    // The title row held open by the window controls, and (the user's
    // case) shown only once there are two tabs.
    // In the default layout and an island layout.
    let layouts = [
        explorer_gpui::domain::layout::DEFAULT_ID,
        explorer_gpui::domain::layout::FLOATING_ISLANDS_ID,
    ];
    let cases = views.into_iter().flat_map(|v| {
        layouts
            .into_iter()
            .flat_map(move |l| [(v, l, true), (v, l, false)])
    });
    for (view, layout, controls) in cases {
        let fx = fixture(cx, 60, (1600., 900.), |s| {
            s.zoom_level = 140.;
            s.thumbnail_size = "small".into();
            s.show_window_controls = controls;
            s.layout_theme = layout.into();
        });
        run(cx, &fx, view);
        let (before, columns) = with_window(cx, &fx, |w, _| tile_grid(w, &fx, 60));
        let first = with_window(cx, &fx, |w, cx| {
            let key = gpui_kit::Keystroke::parse_with_os("ctrl-t", cx.platform_info().os).unwrap();
            w.dispatch_keystroke(key, cx);
            w.render_frame(cx);
            tile_grid(w, &fx, 60)
        });
        settle(cx, &fx);
        assert_eq!(
            fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
            2,
            "{view:?}: a second tab opened"
        );
        let settled = with_window(cx, &fx, |w, _| tile_grid(w, &fx, 60));
        if first.0 != settled.0 {
            let at = first
                .0
                .iter()
                .zip(&settled.0)
                .position(|(a, b)| a != b)
                .unwrap_or(first.0.len().min(settled.0.len()));
            bad.push(format!(
                "{view:?} ({layout}, controls {controls}): the first frame drew {} entries, settled {}; entry {at}: {:?} then {:?}",
                first.0.len(),
                settled.0.len(),
                first.0.get(at),
                settled.0.get(at)
            ));
        }
        if view == CommandId::ViewTiles
            && (first.1 != columns
                || first.0.first().map(|b| b.size.width) != before.first().map(|b| b.size.width))
        {
            bad.push(format!(
                    "Tiles ({layout}, controls {controls}): the first frame's grid is {} columns of {:?}, the source tab's {columns} of {:?}",
                    first.1,
                    first.0.first().map(|b| b.size.width),
                    before.first().map(|b| b.size.width)
                ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// One frame of a folder change, as drawn: the boxes of the new folder's
/// entries and of the old one's, whether the loading message showed, and
/// how long after the change it was drawn.
#[derive(Debug, Clone, PartialEq)]
struct NavFrame {
    new: Vec<Option<Bounds<Pixels>>>,
    old: Vec<Option<Bounds<Pixels>>>,
    loading: bool,
    ms: u128,
}

impl NavFrame {
    fn shows_old(&self) -> bool {
        self.old.iter().any(Option::is_some)
    }
}

fn nav_frame(
    w: &gpui_kit::Window,
    (to, to_names): (&Path, &[String]),
    (from, from_names): (&Path, &[String]),
    ms: u128,
) -> NavFrame {
    let id = |dir: &Path, n: &str| SharedString::from(format!("entry-{}", s(&dir.join(n))));
    NavFrame {
        new: to_names
            .iter()
            .map(|n| w.try_find(id(to, n)).map(|e| e.bounds()))
            .collect(),
        old: from_names
            .iter()
            .map(|n| w.try_find(id(from, n)).map(|e| e.bounds()))
            .collect(),
        loading: gpui_kit::base::test_support::texts(w)
            .iter()
            .any(|t| t.text() == "Loading..."),
        ms,
    }
}

/// Runs `act` (a folder change from `from` to `to`) and returns every
/// distinct frame drawn while the app works through it one task at a
/// time, as the platform would show them (a frame is drawn only when
/// something asked for one), then the frame it settles on, and the frame
/// before it. The clock moves 10 ms at a time while nothing else can run.
fn nav_frames(
    cx: &mut TestAppContext,
    fx: &Fixture,
    to: (&Path, &[String]),
    from: (&Path, &[String]),
    act: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App, &Entity<PaneView>),
) -> (NavFrame, Vec<NavFrame>, NavFrame) {
    let p = pane(cx, fx);
    let start = cx.executor().now();
    let elapsed = |cx: &mut TestAppContext| (cx.executor().now() - start).as_millis();
    let before = with_window(cx, fx, |w, _| nav_frame(w, to, from, 0));
    with_window(cx, fx, |w, cx| {
        act(w, cx, &p);
        // The pointer leaves the list: a hover change under it would
        // redraw the first frame before it showed.
        w.dispatch_event(
            gpui_kit::MouseMoveEvent {
                position: point(px(-50.), px(-50.)),
                pressed_button: None,
                modifiers: Modifiers::default(),
            }
            .to_platform_input(),
            cx,
        );
    });
    let mut frames: Vec<NavFrame> = Vec::new();
    let record = |cx: &mut TestAppContext, frames: &mut Vec<NavFrame>| {
        let ms = elapsed(cx);
        let f = with_window(cx, fx, |w, _| nav_frame(w, to, from, ms));
        if frames
            .last()
            .is_none_or(|l| (&l.new, &l.old, l.loading) != (&f.new, &f.old, f.loading))
        {
            frames.push(f);
        }
    };
    record(cx, &mut frames);
    let wire = s(to.0);
    for _ in 0..200 {
        while cx.executor().tick() {
            record(cx, &mut frames);
        }
        let listed = p.read_with(cx, |p, _| {
            !p.state.is_loading() && p.state.listing().is_some_and(|l| l.path_wire() == wire)
        });
        if listed {
            break;
        }
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(10));
        record(cx, &mut frames);
    }
    settle(cx, fx);
    let ms = elapsed(cx);
    let settled = with_window(cx, fx, |w, _| nav_frame(w, to, from, ms));
    (before, frames, settled)
}

/// USER-5 (the user's recording, Wallpaper → Pictures, Tiles, Small,
/// 140%): after any folder change the first frame that shows the new
/// folder is its settled frame, as the WebView lays a listing out in one
/// pass. The tiles kept the previous folder's scrollbar gutter until an
/// unrelated redraw (943 px, then 953). Every kind of folder change
/// (double-click, Up, the address bar / sidebar / Quick Open, a
/// breadcrumb, Back, Forward; the address bar, sidebar and Quick Open all
/// go through `navigate_active`), overflowing to short and back, in
/// Details, List (Folder Peek on and off) and Tiles, at 100% and 140%,
/// with a listing that lands at once (as a cached one would; the pane
/// keeps none) and one that takes 300 ms. Until the listing lands the old folder stays
/// drawn, and after 150 ms the loading message replaces it
/// (`FileList.svelte`'s `showLoadingSpinner`), never an empty frame.
#[gpui_kit::test]
fn a_folder_change_draws_the_new_folder_settled_in_its_first_frame(cx: &mut TestAppContext) {
    let long: Vec<String> = std::iter::once("a-short".to_string())
        .chain((0..150).map(name))
        .collect();
    let short: Vec<String> = (0..10).map(|i| format!("s-{i:02}.md")).collect();
    let mut bad = Vec::new();
    // List with Folder Peek off is the classic grid of rows.
    let views = [
        (CommandId::ViewTiles, true),
        (CommandId::ViewList, true),
        (CommandId::ViewList, false),
        (CommandId::ViewDetails, true),
    ];
    for (view, peek) in views {
        for zoom in [100., 140.] {
            for latency in [0, 300] {
                let fx = fixture_with(
                    cx,
                    |root| {
                        for n in &long[1..] {
                            fs::write(root.join(n), "x").unwrap();
                        }
                        fs::create_dir(root.join("a-short")).unwrap();
                        for n in &short {
                            fs::write(root.join("a-short").join(n), "x").unwrap();
                        }
                    },
                    (1600., 900.),
                    |s| {
                        s.zoom_level = zoom;
                        s.thumbnail_size = "small".into();
                        s.folder_peek = peek;
                    },
                );
                // The long folder keeps its own Icon Size (the user's
                // Wallpaper), so a change between them changes the tiles.
                let wire = s(&fx.root);
                cx.update(|cx| {
                    AppState::set_folder_tile_size(cx, &wire, ThumbnailSize::Medium);
                    cx.global_mut::<AppState>().listing_latency =
                        std::time::Duration::from_millis(latency)
                });
                run(cx, &fx, view);
                let root = fx.root.clone();
                let sub = root.join("a-short");
                let (r, sb) = ((root.as_path(), &long[..]), (sub.as_path(), &short[..]));
                let sub_wire = s(&sub);
                let root_wire = s(&root);
                type Act =
                    Box<dyn FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App, &Entity<PaneView>)>;
                let ws = fx.ws.clone();
                let dbl = entry_id(&fx, "a-short");
                let steps: Vec<(&str, _, _, Act)> = vec![
                    (
                        "double-click",
                        sb,
                        r,
                        Box::new(move |w, cx, _| w.double_click(dbl, cx)),
                    ),
                    (
                        "up",
                        r,
                        sb,
                        Box::new(|_, cx, p| p.update(cx, |p, cx| p.up(cx))),
                    ),
                    (
                        "address bar / sidebar / Quick Open",
                        sb,
                        r,
                        Box::new(move |_, cx, _| {
                            ws.update(cx, |ws, cx| ws.navigate_active(&sub_wire, cx))
                        }),
                    ),
                    (
                        "breadcrumb",
                        r,
                        sb,
                        Box::new(move |_, cx, p| {
                            p.update(cx, |p, cx| p.navigate_exact(&root_wire, cx))
                        }),
                    ),
                    (
                        "back",
                        sb,
                        r,
                        Box::new(|_, cx, p| p.update(cx, |p, cx| p.back(cx))),
                    ),
                    (
                        "forward",
                        r,
                        sb,
                        Box::new(|_, cx, p| p.update(cx, |p, cx| p.forward(cx))),
                    ),
                ];
                for (kind, to, from, act) in steps {
                    let (before, frames, settled) = nav_frames(cx, &fx, to, from, act);
                    let tag = format!("{view:?} (peek {peek}) {zoom}% {latency}ms {kind}");
                    assert!(
                        settled.new.iter().any(Option::is_some) && !settled.shows_old(),
                        "{tag}: the new folder settled: {settled:?}"
                    );
                    // Each frame shows until the next one is drawn.
                    let until = frames.iter().skip(1).map(|f| f.ms).chain([u128::MAX]);
                    for (f, until) in frames.iter().zip(until) {
                        if f.new.iter().any(Option::is_some) {
                            if f.new != settled.new {
                                let at = f.new.iter().zip(&settled.new).position(|(a, b)| a != b);
                                bad.push(format!(
                                    "{tag}: frame at {} ms drew entry {at:?} at {:?}, settled {:?}",
                                    f.ms,
                                    at.and_then(|i| f.new[i]),
                                    at.and_then(|i| settled.new[i]),
                                ));
                            }
                        } else if f.loading == f.shows_old() {
                            bad.push(format!(
                                "{tag}: frame at {} ms is empty or mixed: {f:?}",
                                f.ms
                            ));
                        } else if f.shows_old() && f.old != before.old {
                            bad.push(format!(
                                "{tag}: frame at {} ms redrew the old folder differently",
                                f.ms
                            ));
                        } else if f.shows_old() && until > 150 || f.loading && f.ms < 150 {
                            bad.push(format!(
                                "{tag}: from {} to {until} ms the frame showed {}",
                                f.ms,
                                if f.shows_old() {
                                    "the old folder"
                                } else {
                                    "the loading message"
                                }
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} bad frames:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

/// USER-5b: a resize lays the list out at its new size in the first frame
/// that shows the new size, in every view and zoom, growing and shrinking.
/// The list's size was read at render from the last paint, so the frame a
/// resize drew laid the grid out for the old size (Tiles' columns, List's
/// rows per column, the gutters), until something else redrew.
#[gpui_kit::test]
fn a_resized_list_draws_its_settled_layout_in_its_first_frame(cx: &mut TestAppContext) {
    let names: Vec<String> = (0..150).map(name).collect();
    let mut bad = Vec::new();
    let views = [
        (CommandId::ViewTiles, true),
        (CommandId::ViewList, true),
        (CommandId::ViewList, false),
        (CommandId::ViewDetails, true),
    ];
    for (view, peek) in views {
        for zoom in [100., 140.] {
            let fx = fixture(cx, 150, (1600., 900.), |s| {
                s.zoom_level = zoom;
                s.thumbnail_size = "small".into();
                s.folder_peek = peek;
            });
            run(cx, &fx, view);
            let root = fx.root.clone();
            let shot = |w: &gpui_kit::Window| -> Vec<Option<Bounds<Pixels>>> {
                names
                    .iter()
                    .map(|n| {
                        let id = SharedString::from(format!("entry-{}", s(&root.join(n))));
                        w.try_find(id).map(|e| e.bounds())
                    })
                    .collect()
            };
            for (w, h) in [(1100., 600.), (1600., 900.), (900., 900.)] {
                // The pointer stays off the list: a hover change under it
                // would redraw the first frame before it showed.
                with_window(cx, &fx, |win, cx| {
                    win.dispatch_event(
                        gpui_kit::MouseMoveEvent {
                            position: point(px(-50.), px(-50.)),
                            pressed_button: None,
                            modifiers: Modifiers::default(),
                        }
                        .to_platform_input(),
                        cx,
                    )
                });
                cx.simulate_window_resize(fx.handle, size(px(w), px(h)));
                let mut frames = vec![with_window(cx, &fx, |win, _| shot(win))];
                while cx.executor().tick() {
                    let f = with_window(cx, &fx, |win, _| shot(win));
                    if frames.last() != Some(&f) {
                        frames.push(f);
                    }
                }
                settle(cx, &fx);
                let settled = with_window(cx, &fx, |win, _| shot(win));
                for (i, f) in frames.iter().enumerate() {
                    if *f != settled {
                        let at = f.iter().zip(&settled).position(|(a, b)| a != b);
                        bad.push(format!(
                            "{view:?} (peek {peek}) {zoom}% to {w}x{h}: frame {i} drew entry {at:?} at {:?}, settled {:?}",
                            at.and_then(|i| f[i]),
                            at.and_then(|i| settled[i]),
                        ));
                    }
                }
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} bad frames:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

/// The context menu's card as last painted: its element box and, when
/// its fill was painted, that quad's clip (window px).
fn menu_card(cx: &mut TestAppContext, fx: &Fixture) -> (Bounds<Pixels>, Option<Bounds<f32>>) {
    with_window(cx, fx, |w, cx| {
        w.render_frame(cx);
        let card = w.find("popup-menu").bounds();
        let scale = w.scale_factor();
        let to = |b: Bounds<gpui_kit::ScaledPixels>| {
            Bounds::new(
                point(b.origin.x.0 / scale, b.origin.y.0 / scale),
                size(b.size.width.0 / scale, b.size.height.0 / scale),
            )
        };
        let near = |a: f32, b: Pixels| (a - f32::from(b)).abs() < 0.5;
        let clip = w.painted_quads().into_iter().find_map(|q| {
            let b = to(q.bounds);
            (near(b.origin.x, card.origin.x)
                && near(b.origin.y, card.origin.y)
                && near(b.size.width, card.size.width)
                && near(b.size.height, card.size.height))
            .then(|| to(q.content_mask.bounds))
        });
        (card, clip)
    })
}

/// AUD-7 (`ContextMenu.svelte:903-918`, `menuReveal`): the context menu
/// enters over 140 ms, its card opening downward from its top edge while
/// it drops 6px into place; under reduced motion it is whole at once.
#[gpui_kit::test]
fn the_context_menu_reveals_downward_and_drops_into_place(cx: &mut TestAppContext) {
    let fx = fixture(cx, 3, (1100., 700.), |_| {});
    background_menu(cx, &fx);
    let (settled, clip) = menu_card(cx, &fx);
    let whole = clip.expect("reduced motion: the card is painted at once");
    keys(cx, &fx, "escape");
    settle(cx, &fx);
    cx.update(|cx| cx.set_reduce_motion(false));
    // `background_menu`'s press, before any of the menu shows.
    let at = list_box(cx, &fx);
    right_click_at(cx, &fx, point(at.right() - px(30.), at.top() + px(150.)));
    let (start, clip) = menu_card(cx, &fx);
    assert_eq!(start.top(), settled.top() - px(6.), "it starts 6px up");
    assert_eq!(clip, None, "nothing of the card shows in its first frame");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(40));
    let (mid, clip) = menu_card(cx, &fx);
    let clip = clip.expect("part of the card shows");
    assert!(
        mid.top() > start.top() && mid.top() < settled.top(),
        "{mid:?}"
    );
    let shown = clip.bottom() - f32::from(mid.top());
    assert!(
        shown > 1. && clip.bottom() < whole.bottom() - 1.,
        "the top {shown}px of {:?} show: {clip:?}, whole {whole:?}",
        mid.size.height
    );
    assert!(
        clip.top() - f32::from(mid.top()) <= whole.top() - f32::from(settled.top()) + 0.5,
        "opened from the top edge: {clip:?} {mid:?}"
    );
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(120));
    let (end, clip) = menu_card(cx, &fx);
    assert_eq!(end, settled, "in place");
    assert_eq!(clip, Some(whole), "the whole card shows");
}

/// #1746, `8b8cb3cd5` (`domain/word-boundary.ts`): Ctrl+Arrow and
/// Ctrl+Backspace in the rename box stop at every punctuation character
/// and at letter/digit changes, in the one-line box and Tiles' wrapping
/// one alike. The kit's own word motion (Unicode word segmentation) took
/// `notes_v2.txt` as one word.
#[gpui_kit::test]
fn rename_word_motion_stops_at_every_punctuation_character(cx: &mut TestAppContext) {
    for view in [CommandId::ViewDetails, CommandId::ViewTiles] {
        let fx = fixture_with(
            cx,
            |root| fs::write(root.join("notes_v2.txt"), "x").unwrap(),
            (1100., 700.),
            |_| {},
        );
        run(cx, &fx, view);
        select_name(cx, &fx, "notes_v2.txt");
        keys(cx, &fx, "f2");
        let p = pane(cx, &fx);
        let selection = |cx: &mut TestAppContext| p.read_with(cx, |p, cx| p.edit_selection(cx));
        keys(cx, &fx, "end");
        assert_eq!(selection(cx), Some(12..12), "{view:?}");
        for stop in [9, 8, 7, 6] {
            keys(cx, &fx, &common::word_chord("ctrl-left"));
            assert_eq!(selection(cx), Some(stop..stop), "{view:?}: ctrl-left");
        }
        keys(cx, &fx, &common::word_chord("ctrl-backspace"));
        assert_eq!(draft(cx, &p).as_deref(), Some("notesv2.txt"), "{view:?}");
        assert_eq!(selection(cx), Some(5..5));
        keys(cx, &fx, &common::word_chord("ctrl-shift-right"));
        assert_eq!(selection(cx), Some(5..6), "{view:?}: shift extends");
        keys(cx, &fx, &common::word_chord("ctrl-right"));
        assert_eq!(selection(cx), Some(7..7), "{view:?}: past the digit");
        keys(cx, &fx, &common::word_chord("ctrl-delete"));
        assert_eq!(draft(cx, &p).as_deref(), Some("notesv2txt"), "{view:?}");
    }
}

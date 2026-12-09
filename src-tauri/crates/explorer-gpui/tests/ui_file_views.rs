//! Headless UI tests for the Details, List and Tiles residuals (backlog
//! batch DV): List's column flow (`list-column-flow.spec`: windowing, the
//! wheel, keys, a short pane), layout stability under long names and
//! rename (`list-layout-stable`, `tiles-rename-no-shift`), rename ownership
//! and lifetime (`rename-per-pane`, `inline-mutation-lifetime`), and the
//! empty-folder cue after a move (`empty-folder-move`, #678).

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::settings::Settings;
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
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    watcher: ManualWatcher,
}

fn s(p: &Path) -> String {
    explorer_gpui::domain::wire::to_wire(p)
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
    let root = fs::canonicalize(dir.path()).unwrap();
    files(&root);
    let start = s(&root);
    let watcher = ManualWatcher::default();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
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
    let fx = Fixture {
        _dir: dir,
        root,
        handle,
        ws,
        watcher,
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

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn type_text(cx: &mut TestAppContext, fx: &Fixture, text: &str) {
    with_window(cx, fx, |w, cx| w.input(text, cx));
    settle(cx, fx);
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run(id));
    settle(cx, fx);
}

fn find(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<SharedString>) -> Option<Bounds<Pixels>> {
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
    assert!(last.right() <= list_box(cx, &fx).right(), "the last column in view");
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

/// "short scrollport keeps four reachable slots" (DV-PR1-1): a List pane
/// under four slots tall keeps its 4-row columns and scrolls down to them:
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
    assert!(entry(cx, &fx, &name(0)).unwrap().top() < top, "rows moved up");
    assert_eq!(flow_offset(cx, &fx), sideways, "columns stayed");
    // Tall again: no vertical scroller and no vertical offset.
    cx.simulate_window_resize(fx.handle, size(px(1100.), px(700.)));
    settle(cx, &fx);
    assert!(flow_rows(cx, &fx) > 4);
    assert!(find(cx, &fx, "list-vbar").is_none());
    let list = list_box(cx, &fx);
    assert!(entry(cx, &fx, &name(0)).unwrap().top() >= list.top());
}

//! Headless UI tests for marquee selection (`marquee-selection-acceptance`,
//! `marquee-preview-settle`, `selection.spec` § Drag Selection, the Folder
//! Peek marquee cases): real temp dirs, real views, simulated pointer
//! events. Each test asserts what the user sees: the band's bounds, the
//! selected entries, the preview's subject.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::model::pane::PaneState;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, InputEvent as _,
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollDelta, ScrollEvent, SharedString, TestAppContext, VisualTestContext, WindowBounds,
    WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

fn s(p: &Path) -> String {
    common::wire(p)
}

/// root/{alpha/{one.txt, two.txt}, beta/, many/{t000..t204}, notes.txt,
/// readme.txt, zeta.md}
fn fixture(cx: &mut TestAppContext) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::create_dir_all(root.join("alpha")).unwrap();
    fs::write(root.join("alpha/one.txt"), "1").unwrap();
    fs::write(root.join("alpha/two.txt"), "2").unwrap();
    fs::create_dir(root.join("beta")).unwrap();
    fs::create_dir(root.join("many")).unwrap();
    for i in 0..205 {
        fs::write(root.join(format!("many/t{i:03}.txt")), "").unwrap();
    }
    fs::write(root.join("notes.txt"), "notes").unwrap();
    fs::write(root.join("readme.txt"), "readme").unwrap();
    fs::write(root.join("zeta.md"), "# zeta").unwrap();
    let start = s(&root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1200.), px(800.)),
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
    };
    settle(cx, &fx);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run::keys(id));
    settle(cx, fx);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn settings(
    cx: &mut TestAppContext,
    fx: &Fixture,
    f: impl FnOnce(&mut explorer_gpui::domain::settings::Settings),
) {
    cx.update(|cx| AppState::update_settings(cx, f));
    settle(cx, fx);
}

fn pane<R>(cx: &mut TestAppContext, fx: &Fixture, f: impl FnOnce(&PaneState) -> R) -> R {
    fx.ws
        .read_with(cx, |ws, cx| f(&ws.active_pane().read(cx).state))
}

fn navigate(cx: &mut TestAppContext, fx: &Fixture, path: &Path) {
    let path = s(path);
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |p, cx| p.navigate(&path, cx))
    });
    settle(cx, fx);
}

fn rel(fx: &Fixture, p: &str) -> String {
    common::rel_to(&s(&fx.root), p)
}

fn selected(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let mut out: Vec<String> = pane(cx, fx, |st| {
        st.selected_entries()
            .into_iter()
            .map(|(p, _)| p)
            .collect::<Vec<String>>()
    })
    .iter()
    .map(|p| rel(fx, p))
    .collect();
    out.sort();
    out
}

fn band(cx: &mut TestAppContext, fx: &Fixture) -> Option<Bounds<Pixels>> {
    cx.update_window(fx.handle, |_, w, _| {
        w.try_find("marquee-band").map(|e| e.bounds())
    })
    .unwrap()
}

fn find(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> Option<Bounds<Pixels>> {
    let id = id.into();
    cx.update_window(fx.handle, move |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

fn entry_id(p: &str) -> SharedString {
    SharedString::from(format!("entry-{p}"))
}

/// Every listed entry that is drawn, with its painted bounds.
fn drawn(cx: &mut TestAppContext, fx: &Fixture) -> Vec<(String, Bounds<Pixels>)> {
    let paths: Vec<String> = pane(cx, fx, |st| (0..st.len()).map(|i| st.path_at(i)).collect());
    paths
        .into_iter()
        .filter_map(|p| find(cx, fx, entry_id(&p)).map(|b| (rel(fx, &p), b)))
        .collect()
}

fn input(cx: &mut TestAppContext, fx: &Fixture, event: gpui_kit::PlatformInput) {
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(event, cx);
    })
    .unwrap();
    settle(cx, fx);
}

fn down(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>, modifiers: Modifiers) {
    hover(cx, fx, at);
    input(
        cx,
        fx,
        MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
}

fn hover(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>) {
    held(cx, fx, at, None);
}

fn held(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>, button: Option<MouseButton>) {
    input(
        cx,
        fx,
        MouseMoveEvent {
            position: at,
            pressed_button: button,
            modifiers: Modifiers::default(),
        }
        .to_platform_input(),
    );
}

/// Moves with the left button held, in a few steps, as a hand does.
fn drag_to(cx: &mut TestAppContext, fx: &Fixture, from: Point<Pixels>, to: Point<Pixels>) {
    for step in 1..=4 {
        let f = step as f32 / 4.0;
        let p = point(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f);
        held(cx, fx, p, Some(MouseButton::Left));
    }
}

fn wheel(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>, dy: f32) {
    input(
        cx,
        fx,
        ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            modifiers: Modifiers::default(),
            touch_phase: gpui_kit::TouchPhase::Moved,
            source: Default::default(),
        }
        .to_platform_input(),
    );
}

fn up(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>) {
    input(
        cx,
        fx,
        MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input(),
    );
}

/// The pane's file list (the band's container).
fn list_bounds(cx: &mut TestAppContext, fx: &Fixture) -> Bounds<Pixels> {
    let id = fx.ws.read_with(cx, |ws, cx| ws.active_pane().read(cx).id);
    find(cx, fx, SharedString::from(format!("pane-{id}"))).expect("the pane's list")
}

fn near(a: Pixels, b: Pixels, tolerance: f32) -> bool {
    (f32::from(a) - f32::from(b)).abs() <= tolerance
}

/// Entries whose painted bounds strictly overlap the rectangle spanned by
/// `a` and `b`.
fn overlapped(
    items: &[(String, Bounds<Pixels>)],
    a: Point<Pixels>,
    b: Point<Pixels>,
) -> Vec<String> {
    let (l, r) = (a.x.min(b.x), a.x.max(b.x));
    let (t, bo) = (a.y.min(b.y), a.y.max(b.y));
    let mut out: Vec<String> = items
        .iter()
        .filter(|(_, e)| e.right() > l && e.left() < r && e.bottom() > t && e.top() < bo)
        .map(|(n, _)| n.clone())
        .collect();
    out.sort();
    out
}

/// `marquee-selection-acceptance`: from the background under the last
/// row, up into the last row's first two entries.
fn acceptance(cx: &mut TestAppContext, view: CommandId, zoom: u32, reverse: bool) {
    acceptance_at(cx, None, view, zoom, reverse)
}

/// [`acceptance`] on a monitor of `scale` (the test window's own is 2).
fn acceptance_at(
    cx: &mut TestAppContext,
    scale: Option<f32>,
    view: CommandId,
    zoom: u32,
    reverse: bool,
) {
    let fx = fixture(cx);
    if let Some(scale) = scale {
        cx.simulate_window_scale_factor_change(fx.handle, scale);
        settle(cx, &fx);
        let now = cx
            .update_window(fx.handle, |_, w, _| w.scale_factor())
            .unwrap();
        assert_eq!(now, scale, "the window moved to the scaled monitor");
    }
    run(cx, &fx, view);
    settings(cx, &fx, |s| s.zoom_level = zoom as f64);
    let items = drawn(cx, &fx);
    assert!(items.len() >= 6, "{items:?}");
    let bottom = items.iter().map(|(_, b)| b.bottom()).max().unwrap();
    let mut last: Vec<&Bounds<Pixels>> = items
        .iter()
        .filter(|(_, b)| near(b.bottom(), bottom, 2.0))
        .map(|(_, b)| b)
        .collect();
    last.sort_by(|a, b| a.left().partial_cmp(&b.left()).unwrap());
    let last = &last[..last.len().min(2)];
    let mut start = point(
        last.iter().map(|b| b.left()).min().unwrap() + px(5.),
        bottom + px(12.),
    );
    let list = list_bounds(cx, &fx);
    let mut end = point(
        last.iter()
            .map(|b| b.right())
            .max()
            .unwrap()
            .min(list.right())
            - px(5.),
        last.iter().map(|b| b.top()).min().unwrap() + px(6.),
    );
    if reverse {
        std::mem::swap(&mut start.x, &mut end.x);
    }
    let expected = overlapped(&items, start, end);
    assert!(
        !expected.is_empty() && expected.len() < items.len(),
        "{expected:?}"
    );

    down(cx, &fx, start, Modifiers::default());
    drag_to(cx, &fx, start, end);
    // The band frames the drag exactly, and the selection is live.
    let b = band(cx, &fx).unwrap_or_else(|| {
        panic!("the band is drawn while dragging: {start:?} {end:?} list {list:?} items {items:?}")
    });
    let (l, r) = (start.x.min(end.x), start.x.max(end.x));
    assert!(
        near(b.left(), l, 1.5)
            && near(b.right(), r, 1.5)
            && near(b.top(), end.y, 1.5)
            && near(b.bottom(), start.y, 1.5),
        "band {b:?} for {start:?} → {end:?}"
    );
    assert_eq!(selected(cx, &fx), expected, "live while held");
    up(cx, &fx, end);
    assert_eq!(band(cx, &fx), None, "the band goes on release");
    assert_eq!(selected(cx, &fx), expected);

    // A release with no move event since the press still commits at the
    // release point (`end({ commit: true })`).
    keys(cx, &fx, "escape");
    assert!(selected(cx, &fx).is_empty());
    down(cx, &fx, start, Modifiers::default());
    up(cx, &fx, end);
    assert_eq!(selected(cx, &fx), expected, "fast release");
}

#[gpui_kit::test]
fn details_forward_marquee_selects_exactly_the_rows_it_overlaps(cx: &mut TestAppContext) {
    acceptance(cx, CommandId::ViewDetails, 100, false);
}

#[gpui_kit::test]
fn details_reverse_marquee_at_150_percent(cx: &mut TestAppContext) {
    acceptance(cx, CommandId::ViewDetails, 150, true);
}

#[gpui_kit::test]
fn list_forward_marquee_at_150_percent(cx: &mut TestAppContext) {
    acceptance(cx, CommandId::ViewList, 150, false);
}

#[gpui_kit::test]
fn list_reverse_marquee(cx: &mut TestAppContext) {
    acceptance(cx, CommandId::ViewList, 100, true);
}

#[gpui_kit::test]
fn tiles_forward_marquee(cx: &mut TestAppContext) {
    acceptance(cx, CommandId::ViewTiles, 100, false);
}

#[gpui_kit::test]
fn tiles_reverse_marquee_at_150_percent(cx: &mut TestAppContext) {
    acceptance(cx, CommandId::ViewTiles, 150, true);
}

/// `4422cd756`: in List and Tiles the band may start anywhere in the
/// empty area, its top edge included: there is no 32px dead zone (only
/// Details stops the band at its header).
#[gpui_kit::test]
fn list_and_tiles_bands_start_at_the_lists_top_edge(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for view in [CommandId::ViewList, CommandId::ViewTiles] {
        run(cx, &fx, view);
        keys(cx, &fx, "escape");
        let items = drawn(cx, &fx);
        let list = list_bounds(cx, &fx);
        let first = items
            .iter()
            .map(|(_, b)| *b)
            .min_by(|a, b| {
                (a.top(), a.left())
                    .partial_cmp(&(b.top(), b.left()))
                    .unwrap()
            })
            .unwrap();
        // From the empty area right of every entry, 4px under the top edge.
        let right = items.iter().map(|(_, b)| b.right()).max().unwrap();
        let start = point(
            (right + px(20.)).min(list.right() - px(4.)),
            list.top() + px(4.),
        );
        let end = point(first.left() + px(5.), first.top() + px(6.));
        let expected = overlapped(&items, start, end);
        assert!(!expected.is_empty(), "{view:?}: {items:?}");
        down(cx, &fx, start, Modifiers::default());
        drag_to(cx, &fx, start, end);
        assert!(band(cx, &fx).is_some(), "{view:?}: the band is drawn");
        up(cx, &fx, end);
        assert_eq!(selected(cx, &fx), expected, "{view:?}");
    }
}

#[gpui_kit::test]
fn details_rows_are_selected_by_the_band_and_span_the_list(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let notes = find(cx, &fx, entry_id(&s(&fx.root.join("notes.txt")))).unwrap();
    let zeta = find(cx, &fx, entry_id(&s(&fx.root.join("zeta.md")))).unwrap();
    let list = list_bounds(cx, &fx);
    // Rows span the list (and the grid beyond it when it scrolls sideways),
    // so a band anywhere across them selects whole rows.
    assert!(
        near(zeta.left(), list.left(), 1.0) && zeta.right() >= list.right(),
        "{zeta:?} {list:?}"
    );
    let start = point(zeta.left() + px(400.), zeta.bottom() + px(30.));
    let end = point(zeta.left() + px(420.), notes.bottom() + px(4.));
    down(cx, &fx, start, Modifiers::default());
    drag_to(cx, &fx, start, end);
    up(cx, &fx, end);
    assert_eq!(selected(cx, &fx), ["readme.txt", "zeta.md"]);
    // The edge that only touches a row does not take it (#756).
    let touch = point(end.x, notes.bottom());
    down(cx, &fx, start, Modifiers::default());
    up(cx, &fx, touch);
    assert_eq!(selected(cx, &fx), ["readme.txt", "zeta.md"]);
    // A plain click on the background clears, as the band is empty.
    down(cx, &fx, start, Modifiers::default());
    up(cx, &fx, start);
    assert!(selected(cx, &fx).is_empty());
}

/// A press and its release can arrive before the next frame is drawn (a
/// fast click, a busy frame). The release still ends the gesture: a plain
/// background click clears the selection and leaves no band behind.
#[gpui_kit::test]
fn a_release_before_the_next_frame_still_ends_the_band(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let zeta = find(cx, &fx, entry_id(&s(&fx.root.join("zeta.md")))).unwrap();
    let at = point(zeta.left() + px(400.), zeta.bottom() + px(30.));
    keys(cx, &fx, "ctrl-a");
    assert!(!selected(cx, &fx).is_empty());
    hover(cx, &fx, at);
    cx.update_window(fx.handle, |_, w, cx| {
        let down = MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        };
        let up = MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
        };
        w.dispatch_event(down.to_platform_input(), cx);
        w.dispatch_event(up.to_platform_input(), cx);
    })
    .unwrap();
    settle(cx, &fx);
    assert!(band(cx, &fx).is_none(), "no band left on screen");
    assert!(
        selected(cx, &fx).is_empty(),
        "the click cleared the selection"
    );
}

#[gpui_kit::test]
fn ctrl_adds_to_the_selection_and_keeps_the_cursor_and_anchor(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let alpha = s(&fx.root.join("alpha"));
    cx.update_window(fx.handle, |_, w, cx| w.click(entry_id(&alpha), cx))
        .unwrap();
    settle(cx, &fx);
    let zeta = find(cx, &fx, entry_id(&s(&fx.root.join("zeta.md")))).unwrap();
    let start = point(zeta.left() + px(300.), zeta.bottom() + px(20.));
    let end = point(zeta.left() + px(320.), zeta.top() + px(4.));
    let ctrl = Modifiers {
        control: true,
        ..Default::default()
    };
    down(cx, &fx, start, ctrl);
    drag_to(cx, &fx, start, end);
    up(cx, &fx, end);
    assert_eq!(selected(cx, &fx), ["alpha", "zeta.md"]);
    // The keyboard cursor and range anchor did not move (TraceExplorer #61).
    let (cursor, anchor) = pane(cx, &fx, |st| {
        (
            st.selection.cursor().map(str::to_string),
            st.selection.anchor().map(str::to_string),
        )
    });
    assert_eq!(
        (cursor.as_deref(), anchor.as_deref()),
        (Some(alpha.as_str()), Some(alpha.as_str()))
    );
    // Shift+Down extends from that anchor.
    keys(cx, &fx, "shift-down");
    assert_eq!(selected(cx, &fx), ["alpha", "beta"]);
}

#[gpui_kit::test]
fn the_preview_waits_for_the_drag_to_settle(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    settings(cx, &fx, |s| s.show_preview_pane = true);
    let notes = s(&fx.root.join("notes.txt"));
    cx.update_window(fx.handle, |_, w, cx| w.click(entry_id(&notes), cx))
        .unwrap();
    settle(cx, &fx);
    let subject = |cx: &mut TestAppContext| {
        fx.ws.read_with(cx, |ws, cx| {
            ws.preview().read(cx).subject().map(|s| rel(&fx, &s.path))
        })
    };
    assert_eq!(subject(cx).as_deref(), Some("notes.txt"));
    let zeta = find(cx, &fx, entry_id(&s(&fx.root.join("zeta.md")))).unwrap();
    let start = point(zeta.left() + px(100.), zeta.bottom() + px(20.));
    let end = point(zeta.left() + px(120.), zeta.top() + px(6.));
    down(cx, &fx, start, Modifiers::default());
    drag_to(cx, &fx, start, end);
    // The band crosses one file: it is selected, but not previewed (#1169).
    assert_eq!(selected(cx, &fx), ["zeta.md"]);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    settle(cx, &fx);
    assert_eq!(subject(cx).as_deref(), Some("notes.txt"));
    up(cx, &fx, end);
    assert_eq!(subject(cx).as_deref(), Some("zeta.md"));
}

#[gpui_kit::test]
fn a_missed_release_ends_the_drag_without_applying_the_move(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let zeta = find(cx, &fx, entry_id(&s(&fx.root.join("zeta.md")))).unwrap();
    let alpha = find(cx, &fx, entry_id(&s(&fx.root.join("alpha")))).unwrap();
    let start = point(zeta.left() + px(100.), zeta.bottom() + px(20.));
    let end = point(zeta.left() + px(120.), zeta.top() + px(6.));
    down(cx, &fx, start, Modifiers::default());
    drag_to(cx, &fx, start, end);
    assert_eq!(selected(cx, &fx), ["zeta.md"]);
    // The button came up outside the window: the next move reports none.
    let top = point(end.x, alpha.top() + px(4.));
    held(cx, &fx, top, None);
    assert_eq!(band(cx, &fx), None, "the drag ended");
    assert_eq!(
        selected(cx, &fx),
        ["zeta.md"],
        "the buttonless move selected nothing"
    );
    // Later moves are plain hovers.
    hover(cx, &fx, point(top.x, top.y + px(40.)));
    assert_eq!(selected(cx, &fx), ["zeta.md"]);
}

#[gpui_kit::test]
fn a_release_outside_the_list_ends_and_commits(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let zeta = find(cx, &fx, entry_id(&s(&fx.root.join("zeta.md")))).unwrap();
    let readme = find(cx, &fx, entry_id(&s(&fx.root.join("readme.txt")))).unwrap();
    let start = point(zeta.left() + px(100.), zeta.bottom() + px(20.));
    // Over the sidebar, level with readme.txt: clamped to the list's edge.
    let end = point(px(5.), readme.top() + px(6.));
    down(cx, &fx, start, Modifiers::default());
    drag_to(cx, &fx, start, end);
    let b = band(cx, &fx).unwrap();
    assert!(
        b.left() >= zeta.left() - px(1.),
        "clamped to the list: {b:?}"
    );
    up(cx, &fx, end);
    assert_eq!(band(cx, &fx), None);
    assert_eq!(selected(cx, &fx), ["readme.txt", "zeta.md"]);
    hover(cx, &fx, point(start.x, zeta.top()));
    assert_eq!(
        selected(cx, &fx),
        ["readme.txt", "zeta.md"],
        "not stuck dragging"
    );
}

#[gpui_kit::test]
fn blur_and_a_right_press_cancel_the_drag(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let zeta = find(cx, &fx, entry_id(&s(&fx.root.join("zeta.md")))).unwrap();
    let start = point(zeta.left() + px(100.), zeta.bottom() + px(20.));
    let end = point(zeta.left() + px(120.), zeta.top() + px(6.));
    down(cx, &fx, start, Modifiers::default());
    drag_to(cx, &fx, start, end);
    assert!(band(cx, &fx).is_some());
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    settle(cx, &fx);
    VisualTestContext::from_window(fx.handle, cx).deactivate_window();
    settle(cx, &fx);
    assert_eq!(band(cx, &fx), None, "window blur ends the drag");

    down(cx, &fx, start, Modifiers::default());
    drag_to(cx, &fx, start, end);
    assert!(band(cx, &fx).is_some());
    input(
        cx,
        &fx,
        MouseDownEvent {
            button: MouseButton::Right,
            position: end,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    assert_eq!(band(cx, &fx), None, "a context menu press ends the drag");
}

#[gpui_kit::test]
fn the_header_and_peek_status_rows_start_no_band(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let notes = s(&fx.root.join("notes.txt"));
    cx.update_window(fx.handle, |_, w, cx| w.click(entry_id(&notes), cx))
        .unwrap();
    settle(cx, &fx);
    let header = find(cx, &fx, "details-header").unwrap();
    let on_header = point(header.right() - px(60.), header.center().y);
    down(cx, &fx, on_header, Modifiers::default());
    assert_eq!(band(cx, &fx), None);
    up(cx, &fx, on_header);
    assert_eq!(
        selected(cx, &fx),
        ["notes.txt"],
        "a header press keeps the selection"
    );
    // An open empty folder's "Empty" row is not the background.
    let beta = s(&fx.root.join("beta"));
    cx.update_window(fx.handle, |_, w, cx| {
        w.click(SharedString::from(format!("caret-{beta}")), cx)
    })
    .unwrap();
    settle(cx, &fx);
    let empty = find(cx, &fx, SharedString::from(format!("peek-state-{beta}"))).unwrap();
    down(cx, &fx, empty.center(), Modifiers::default());
    assert_eq!(band(cx, &fx), None);
    up(cx, &fx, empty.center());
    assert_eq!(selected(cx, &fx), ["notes.txt"]);
}

#[gpui_kit::test]
fn details_band_takes_peeked_rows_and_skips_status_rows(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    for folder in ["alpha", "beta"] {
        let p = s(&fx.root.join(folder));
        cx.update_window(fx.handle, |_, w, cx| {
            w.click(SharedString::from(format!("caret-{p}")), cx)
        })
        .unwrap();
        settle(cx, &fx);
    }
    let two = find(cx, &fx, entry_id(&s(&fx.root.join("alpha/two.txt")))).unwrap();
    let zeta = find(cx, &fx, entry_id(&s(&fx.root.join("zeta.md")))).unwrap();
    // From the bottom right up into alpha/two.txt.
    let list = list_bounds(cx, &fx);
    let start = point(list.right() - px(40.), zeta.bottom() + px(30.));
    let end = point(zeta.left() + px(30.), two.top() + px(1.));
    down(cx, &fx, start, Modifiers::default());
    drag_to(cx, &fx, start, end);
    up(cx, &fx, end);
    assert_eq!(
        selected(cx, &fx),
        [
            "alpha/two.txt",
            "beta",
            "many",
            "notes.txt",
            "readme.txt",
            "zeta.md"
        ]
    );
}

#[gpui_kit::test]
fn list_band_skips_card_rows_scrolled_out_of_their_card(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewList);
    let many = s(&fx.root.join("many"));
    cx.update_window(fx.handle, |_, w, cx| {
        w.click(SharedString::from(format!("caret-{many}")), cx)
    })
    .unwrap();
    settle(cx, &fx);
    let card = find(cx, &fx, SharedString::from(format!("list-card-{many}"))).unwrap();
    let items = drawn(cx, &fx);
    let zeta = items.iter().find(|(n, _)| n == "zeta.md").unwrap().1;
    // From the background beside the column, across the whole card: every
    // row the card shows, and nothing it does not.
    let start = point(card.right() + px(20.), zeta.bottom() + px(20.));
    let end = point(card.left() + px(30.), card.top() + px(2.));
    down(cx, &fx, start, Modifiers::default());
    drag_to(cx, &fx, start, end);
    up(cx, &fx, end);
    let got = selected(cx, &fx);
    let shown: Vec<String> = items
        .iter()
        .filter(|(n, b)| {
            n.starts_with("many/") && b.top() >= card.top() && b.bottom() <= card.bottom() + px(0.5)
        })
        .map(|(n, _)| n.clone())
        .collect();
    assert!(!shown.is_empty());
    let taken: Vec<String> = got
        .iter()
        .filter(|n| n.starts_with("many/"))
        .cloned()
        .collect();
    assert_eq!(taken, shown, "every row shown in the card is taken");

    // Scroll the card by half a row: its first row now overhangs the card's
    // top, under the folder's own row. A band over that strip takes only
    // the folder: the overhang is clipped away (#1240).
    keys(cx, &fx, "escape");
    wheel(cx, &fx, card.center(), -15.);
    let items = drawn(cx, &fx);
    let overhang = items
        .iter()
        .find(|(n, b)| n.starts_with("many/") && b.top() < card.top() && b.bottom() > card.top())
        .map(|(n, _)| n.clone())
        .expect("a row is half scrolled out of the card's top");
    let start = point(card.right() + px(20.), card.top() - px(1.));
    let end = point(card.left() + px(30.), card.top() - px(10.));
    down(cx, &fx, start, Modifiers::default());
    drag_to(cx, &fx, start, end);
    up(cx, &fx, end);
    let got = selected(cx, &fx);
    assert!(!got.contains(&overhang), "{overhang} is clipped: {got:?}");
    assert_eq!(got, ["many"]);
}

#[gpui_kit::test]
fn tiles_band_takes_tiles_inside_an_open_panel(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewTiles);
    let alpha = s(&fx.root.join("alpha"));
    cx.update_window(fx.handle, |_, w, cx| {
        w.click(SharedString::from(format!("caret-{alpha}")), cx)
    })
    .unwrap();
    settle(cx, &fx);
    let panel = find(cx, &fx, SharedString::from(format!("tile-panel-{alpha}"))).unwrap();
    let one = find(cx, &fx, entry_id(&s(&fx.root.join("alpha/one.txt")))).unwrap();
    // From below the panel, up into its first tile.
    let start = point(one.left() + px(5.), panel.bottom() + px(20.));
    let end = point(one.right() - px(5.), one.top() + px(6.));
    down(cx, &fx, start, Modifiers::default());
    drag_to(cx, &fx, start, end);
    up(cx, &fx, end);
    assert_eq!(selected(cx, &fx), ["alpha/one.txt"]);
}

#[gpui_kit::test]
fn scrolling_under_a_still_band_reselects(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewTiles);
    navigate(cx, &fx, &fx.root.join("many"));
    let first = find(cx, &fx, entry_id(&s(&fx.root.join("many/t000.txt")))).unwrap();
    hover(cx, &fx, first.center());
    wheel(cx, &fx, first.center(), -100_000.);
    let items = drawn(cx, &fx);
    let last = items.iter().find(|(n, _)| n == "many/t204.txt").unwrap().1;
    // Right of the last tile of the short last row, up into the row above.
    let start = point(last.right() + px(40.), last.bottom() - px(6.));
    let end = point(last.right() + px(60.), last.top() - px(20.));
    down(cx, &fx, start, Modifiers::default());
    drag_to(cx, &fx, start, end);
    let before = selected(cx, &fx);
    assert!(!before.is_empty(), "the band reaches the row above");
    // Wheel up two rows with the pointer still: other tiles pass under it.
    wheel(cx, &fx, end, 200.);
    let items = drawn(cx, &fx);
    let b = band(cx, &fx).unwrap();
    let expected = overlapped(&items, b.origin, point(b.right(), b.bottom()));
    let after = selected(cx, &fx);
    assert_ne!(after, before, "the scroll changed what the band covers");
    assert_eq!(after, expected);
    up(cx, &fx, end);
}

/// `list-peek-in-place.spec.ts` "keyboard, marquee and drops work across
/// the spill's column break" (#1365): after "+N more" spills a folder's rows
/// into the rest of its column and the next, a band from the background
/// under the first column's last row up into the next column selects the
/// spilled rows it crosses in both columns, and only those.
#[gpui_kit::test]
fn a_band_across_a_spills_column_break_takes_rows_in_both_columns(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewList);
    let many = s(&fx.root.join("many"));
    cx.update_window(fx.handle, |_, w, cx| {
        w.click(SharedString::from(format!("caret-{many}")), cx)
    })
    .unwrap();
    settle(cx, &fx);
    // TEXT-O1: "+N more" is a `<button>`, its text at `letter-spacing:
    // normal`, not the body's.
    let (painted, webkit) = common::form_control_text_widths(cx, fx.handle, |t| {
        t.starts_with('+') && t.ends_with(" more")
    });
    assert!(
        (painted - webkit).abs() < 0.01,
        "TEXT-O1 +N more: {painted} vs WebKit's {webkit}"
    );
    cx.update_window(fx.handle, |_, w, cx| {
        w.click(SharedString::from(format!("list-more-{many}")), cx)
    })
    .unwrap();
    settle(cx, &fx);
    assert!(
        find(cx, &fx, SharedString::from(format!("list-card-{many}"))).is_none(),
        "spilled"
    );
    let items: Vec<(String, Bounds<Pixels>)> = drawn(cx, &fx)
        .into_iter()
        .filter(|(n, _)| n.starts_with("many/"))
        .collect();
    let header = find(cx, &fx, entry_id(&many)).unwrap();
    let col0: Vec<&Bounds<Pixels>> = items
        .iter()
        .filter(|(_, b)| near(b.left(), header.left(), 1.0))
        .map(|(_, b)| b)
        .collect();
    let col1_left = items
        .iter()
        .map(|(_, b)| b.left())
        .filter(|l| *l > header.right())
        .fold(px(f32::MAX), |a, b| a.min(b));
    assert!(
        col0.len() >= 4 && col1_left < px(f32::MAX),
        "spill crosses a column break"
    );
    let last0 = col0.iter().map(|b| b.bottom()).max().unwrap();
    let fourth_up = last0 - (col0[0].size.height + px(4.)) * 3.5;
    let start = point(header.left() + px(30.), last0 + px(1.));
    let end = point(col1_left + px(60.), fourth_up);
    let expected = overlapped(&items, start, end);
    let in_col0 = expected
        .iter()
        .filter(|n| {
            items
                .iter()
                .any(|(m, b)| m == *n && near(b.left(), header.left(), 1.0))
        })
        .count();
    assert!(
        in_col0 >= 3 && expected.len() > in_col0,
        "rows from both columns: {expected:?}"
    );
    down(cx, &fx, start, Modifiers::default());
    drag_to(cx, &fx, start, end);
    up(cx, &fx, end);
    assert_eq!(selected(cx, &fx), expected);
}

/// `scaled-marquee.spec` (native, `LN:scaled-marquee`): at fractional app
/// zooms (125 and 150%) and at 200%, in every view and both directions,
/// the band frames the drag and selects exactly the entries it overlaps.
/// Hit testing reads the painted window-pixel bounds, so the zoom needs no
/// conversion; a monitor scale multiplies the same bounds
/// ([`the_band_selects_exact_entries_on_fractional_monitor_scales`]).
#[gpui_kit::test]
fn the_band_selects_exact_entries_at_fractional_and_double_zoom(cx: &mut TestAppContext) {
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        for zoom in [125, 150, 200] {
            for reverse in [false, true] {
                acceptance(cx, view, zoom, reverse);
            }
        }
    }
}

/// `scaled-marquee.spec`'s monitors (DV-SM-1): at an output scale of 1,
/// 1.25 and 1.5, times 100 and 130% app zoom, in every view and both
/// directions, the band frames the drag and selects exactly what it
/// overlaps. Only a compositor's own rounding of a fractional scale is
/// left to a native run.
#[gpui_kit::test]
fn the_band_selects_exact_entries_on_fractional_monitor_scales(cx: &mut TestAppContext) {
    for scale in [1.0, 1.25, 1.5] {
        for zoom in [100, 130] {
            for view in [
                CommandId::ViewDetails,
                CommandId::ViewList,
                CommandId::ViewTiles,
            ] {
                for reverse in [false, true] {
                    acceptance_at(cx, Some(scale), view, zoom, reverse);
                }
            }
        }
    }
}

/// #2571: a List card's grip and its "+N more" hang over the next row in
/// the column. A press there neither selects that row nor costs the next
/// drag on empty background its band.
#[gpui_kit::test]
fn a_cards_grip_and_button_leave_the_next_row_and_drag_alone(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewList);
    let many = s(&fx.root.join("many"));
    cx.update_window(fx.handle, |_, w, cx| {
        w.click(SharedString::from(format!("caret-{many}")), cx)
    })
    .unwrap();
    settle(cx, &fx);
    keys(cx, &fx, "escape");
    let before = selected(cx, &fx);
    for id in ["list-grip", "list-more"] {
        let id = SharedString::from(format!("{id}-{many}"));
        let control = find(cx, &fx, id.clone()).unwrap();
        // Its lowest part, which lies over the row under it.
        let low = point(control.center().x, control.bottom() - px(1.));
        let row = find(cx, &fx, entry_id(&s(&fx.root.join("notes.txt")))).unwrap();
        assert!(row.contains(&low), "{id} at {low:?} is over {row:?}");
        down(cx, &fx, low, Modifiers::default());
        assert_eq!(selected(cx, &fx), before, "{id} selects nothing");
        // Released off the button, so it does not act.
        let card = find(cx, &fx, SharedString::from(format!("list-card-{many}"))).unwrap();
        let empty = point(card.right() + px(60.), card.bottom() + px(120.));
        up(cx, &fx, empty);
        down(cx, &fx, empty, Modifiers::default());
        drag_to(cx, &fx, empty, empty - point(px(30.), px(30.)));
        assert!(band(cx, &fx).is_some(), "the drag after {id} draws a band");
        up(cx, &fx, empty - point(px(30.), px(30.)));
    }
}

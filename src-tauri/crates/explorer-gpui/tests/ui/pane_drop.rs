//! Bookmarks, Miller folders and tabs dropped on a pane's edge
//! open in a new pane there (#2369), and another pane moves there (#2466): the right folder, side and pane, a
//! highlight under the pointer, where a new pane (or the preview, #2469) then stands, and nothing lit or changed
//! by any other release.

use crate::common;

use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::file_picker::PickerRequest;
use explorer_gpui::domain::layout::{DEFAULT_ID, FLOATING_ISLANDS_ID, TERMINAL_ID};
use explorer_gpui::domain::pane_drop::GLIDE;
use explorer_gpui::domain::settings::Settings;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::model::workspace::{PaneId, Side};
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::theme::Tokens;
use explorer_gpui::ui::workspace::{NavigateTo, WorkspaceView};
use gpui_kit::test::TestWindowExt;
use gpui_kit::InputEvent as _;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, CursorStyle, ElementId, Entity,
    FileDropEvent, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    PlatformInput, Point, SharedString, TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

const SIDES: [Side; 4] = [Side::Left, Side::Right, Side::Up, Side::Down];

/// A window on root/work/proj/{src/, notes.txt}, beside work/{assets,
/// other} and docs/inner, with `docs` bookmarked.
fn fixture_with(cx: &mut TestAppContext, settings: impl FnOnce(&mut Settings)) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    for d in ["work/proj/src", "work/assets", "work/other", "docs/inner"] {
        fs::create_dir_all(root.join(d)).unwrap();
    }
    fs::write(root.join("work/proj/notes.txt"), "notes").unwrap();
    let start = common::wire(&root.join("work/proj"));
    let docs = common::wire(&root.join("docs"));
    let home = common::wire(&root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.settings.new_tab_home = false;
        state.blocking = ui::app_state::BlockingPool::Executor;
        state.home = home;
        state.watcher = Rc::new(ManualWatcher::default());
        state.store.add_bookmark(&docs);
        settings(&mut state.settings);
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1280.), px(800.)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, move |w, cx| {
            cx.new(|cx| WorkspaceView::new(start, w, cx))
        })
        .expect("window")
    });
    cx.update_window(handle, |_, w, _| w.activate_window())
        .unwrap();
    let fx = Fixture {
        _dir: dir,
        root,
        handle,
        ws,
    };
    settle(cx, &fx);
    fx
}

fn fixture(cx: &mut TestAppContext) -> Fixture {
    fixture_with(cx, |_| {})
}

/// As on macOS, only the tabs hold the strip open: it goes, and the panes
/// grow into its row, once one tab is left.
fn fixture_without_controls(cx: &mut TestAppContext) -> Fixture {
    fixture_with(cx, |s| s.show_window_controls = false)
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run::keys(id));
    settle(cx, fx);
}

/// Opens `rel` in a new tab, which becomes the active one.
fn open_tab(cx: &mut TestAppContext, fx: &Fixture, rel: &str) {
    run(cx, fx, CommandId::NewTab);
    let path = common::wire(&fx.root.join(rel));
    cx.dispatch_action(fx.handle, NavigateTo(path));
    settle(cx, fx);
}

fn show_tab(cx: &mut TestAppContext, fx: &Fixture, i: usize) {
    let at = find(cx, fx, ("tab", i)).expect("tab").center();
    press(cx, fx, at);
    release(cx, fx, at);
}

fn find(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> Option<Bounds<Pixels>> {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

fn named(cx: &mut TestAppContext, fx: &Fixture, id: String) -> Bounds<Pixels> {
    find(cx, fx, SharedString::from(id.clone())).unwrap_or_else(|| panic!("{id} drawn"))
}

/// The bookmark's row, by its label.
fn bookmark(cx: &mut TestAppContext, fx: &Fixture) -> Point<Pixels> {
    let id = (0..12)
        .map(|i| format!("side-Bookmarks-{i}"))
        .find(|id| {
            let id = ElementId::from(SharedString::from(id.clone()));
            cx.update_window(fx.handle, |_, w, _| {
                gpui_kit::base::test_support::texts(w)
                    .into_iter()
                    .any(|t| t.path().contains(&id) && t.text() == "docs")
            })
            .unwrap()
        })
        .expect("a docs row");
    named(cx, fx, id).center()
}

fn miller_entry(cx: &mut TestAppContext, fx: &Fixture, rel: &str) -> Bounds<Pixels> {
    let path = common::wire(&fx.root.join(rel));
    named(cx, fx, format!("miller-entry-{path}"))
}

fn send(cx: &mut TestAppContext, fx: &Fixture, e: gpui_kit::PlatformInput) {
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(e, cx);
    })
    .unwrap();
    settle(cx, fx);
}

fn moved(cx: &mut TestAppContext, fx: &Fixture, position: Point<Pixels>, held: bool) {
    let e = MouseMoveEvent {
        position,
        pressed_button: held.then_some(MouseButton::Left),
        modifiers: Modifiers::default(),
    };
    send(cx, fx, e.to_platform_input());
}

fn press(cx: &mut TestAppContext, fx: &Fixture, position: Point<Pixels>) {
    moved(cx, fx, position, false);
    let e = MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    send(cx, fx, e.to_platform_input());
}

fn release(cx: &mut TestAppContext, fx: &Fixture, position: Point<Pixels>) {
    let e = MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::default(),
        click_count: 1,
    };
    send(cx, fx, e.to_platform_input());
}

fn move_to(cx: &mut TestAppContext, fx: &Fixture, from: Point<Pixels>, to: Point<Pixels>) {
    for step in 1..=5 {
        let f = step as f32 / 5.;
        let at = point(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f);
        moved(cx, fx, at, true);
    }
}

/// Presses at `from` and carries the drag to `to`, the button still held.
fn hold(cx: &mut TestAppContext, fx: &Fixture, from: Point<Pixels>, to: Point<Pixels>) {
    press(cx, fx, from);
    move_to(cx, fx, from, to);
}

fn hold_tab(cx: &mut TestAppContext, fx: &Fixture, i: usize, to: Point<Pixels>) {
    let from = find(cx, fx, ("tab", i)).expect("tab").center();
    hold(cx, fx, from, to);
}

fn lit(cx: &mut TestAppContext, fx: &Fixture) -> Option<Bounds<Pixels>> {
    fx.ws.read_with(cx, |ws, _| ws.new_pane_highlight())
}

fn glow(cx: &mut TestAppContext, fx: &Fixture) -> Option<(Bounds<Pixels>, f32)> {
    fx.ws.read_with(cx, |ws, cx| {
        ws.new_pane_glow(cx.background_executor().now())
    })
}

fn panes(cx: &mut TestAppContext, fx: &Fixture) -> Vec<PaneId> {
    fx.ws
        .read_with(cx, |ws, _| ws.workspace().active_tab().panes())
}

fn active(cx: &mut TestAppContext, fx: &Fixture) -> PaneId {
    fx.ws.read_with(cx, |ws, _| ws.workspace().active_pane())
}

fn tab_count(cx: &mut TestAppContext, fx: &Fixture) -> usize {
    fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len())
}

/// The folder a pane shows, from the fixture's root.
fn folder(cx: &mut TestAppContext, fx: &Fixture, pane: PaneId) -> String {
    let path = fx.ws.read_with(cx, |ws, cx| {
        ws.pane(pane).unwrap().read(cx).state.path().to_string()
    });
    let root = common::wire(&fx.root);
    // As the tests spell it: Windows' paths have backslashes.
    path.trim_start_matches(&root)
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_string()
}

fn frame(cx: &mut TestAppContext, fx: &Fixture, pane: PaneId) -> Bounds<Pixels> {
    named(cx, fx, format!("pane-frame-{pane}"))
}

/// A point `inset` in from the middle of `area`'s `side`.
fn edge(area: Bounds<Pixels>, side: Side, inset: f32) -> Point<Pixels> {
    let (c, inset) = (area.center(), px(inset));
    match side {
        Side::Left => point(area.left() + inset, c.y),
        Side::Right => point(area.right() - inset, c.y),
        Side::Up => point(c.x, area.top() + inset),
        Side::Down => point(c.x, area.bottom() - inset),
    }
}

fn pane_column(cx: &mut TestAppContext, fx: &Fixture) -> Bounds<Pixels> {
    find(cx, fx, "pane-column").expect("the panes")
}

fn assert_same_box(a: Bounds<Pixels>, b: Bounds<Pixels>, case: &str) {
    let near = |a: Pixels, b: Pixels| f32::from(a - b).abs() <= 0.51;
    assert!(
        near(a.left(), b.left())
            && near(a.top(), b.top())
            && near(a.right(), b.right())
            && near(a.bottom(), b.bottom()),
        "{case}: {a:?} against {b:?}"
    );
}

/// `new` stands on `side` of `old`, and has the focus.
fn assert_side(
    cx: &mut TestAppContext,
    fx: &Fixture,
    (new, old): (PaneId, PaneId),
    side: Side,
    case: &str,
) {
    let (n, o) = (frame(cx, fx, new), frame(cx, fx, old));
    let beyond = match side {
        Side::Left => n.right() <= o.left(),
        Side::Right => n.left() >= o.right(),
        Side::Up => n.bottom() <= o.top(),
        Side::Down => n.top() >= o.bottom(),
    };
    assert!(beyond, "{case}: {n:?} on the {side:?} of {o:?}");
    assert_eq!(active(cx, fx), new, "{case}: the new pane has the focus");
}

/// Every path on disk, from the fixture's root.
fn disk(fx: &Fixture) -> Vec<String> {
    fn walk(at: &std::path::Path, out: &mut Vec<String>) {
        for e in fs::read_dir(at).unwrap() {
            let p = e.unwrap().path();
            out.push(p.display().to_string());
            if p.is_dir() {
                walk(&p, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(&fx.root, &mut out);
    out.sort();
    out
}

// ── What each drag opens ─────────────────────────────────────────────────

#[gpui_kit::test]
fn a_bookmark_opens_in_a_new_pane_on_the_nearest_side(cx: &mut TestAppContext) {
    for side in SIDES {
        let fx = fixture(cx);
        let case = format!("{side:?}");
        let old = active(cx, &fx);
        let before = disk(&fx);
        let from = bookmark(cx, &fx);
        // Deep in the pane: a bookmark has no other use for its middle.
        let to = edge(pane_column(cx, &fx), side, 200.);
        hold(cx, &fx, from, to);
        let highlight = lit(cx, &fx).unwrap_or_else(|| panic!("{case}: lit"));
        assert_eq!(panes(cx, &fx), [old], "{case}: nothing moves yet");
        let cursor = cx.update(|cx| cx.active_drag_cursor_style());
        assert_eq!(cursor, Some(CursorStyle::Arrow), "{case}: allowed there");
        release(cx, &fx, to);

        let new = active(cx, &fx);
        assert_eq!(panes(cx, &fx).len(), 2, "{case}");
        assert_eq!(folder(cx, &fx, new), "docs", "{case}");
        assert_eq!(folder(cx, &fx, old), "work/proj", "{case}");
        assert_side(cx, &fx, (new, old), side, &case);
        let box_ = frame(cx, &fx, new);
        assert_same_box(highlight, box_, &case);
        assert_eq!(lit(cx, &fx), None, "{case}: dark after the drop");
        assert_eq!(glow(cx, &fx), None, "{case}: dark after the drop");
        assert_eq!(disk(&fx), before, "{case}");
        let bookmarks = cx.update(|cx| AppState::get(cx).store.bookmarks.clone());
        assert_eq!(bookmarks.len(), 1, "{case}: the bookmark stays");
        let saved = cx.update(|cx| {
            AppState::get(cx).store.session[0].tabs[0]
                .layout
                .leaves()
                .len()
        });
        assert_eq!(saved, 2, "{case}: the session has the split");
    }
}

#[gpui_kit::test]
fn a_miller_folder_opens_at_an_edge_and_moves_in_the_middle(cx: &mut TestAppContext) {
    for side in SIDES {
        let fx = fixture(cx);
        run(cx, &fx, CommandId::MillerLayers1);
        let case = format!("{side:?}");
        let old = active(cx, &fx);
        let before = disk(&fx);
        let from = miller_entry(cx, &fx, "work/assets").center();
        let to = edge(pane_column(cx, &fx), side, 12.);
        hold(cx, &fx, from, to);
        let highlight = lit(cx, &fx).unwrap_or_else(|| panic!("{case}: lit"));
        release(cx, &fx, to);

        let new = active(cx, &fx);
        assert_eq!(panes(cx, &fx).len(), 2, "{case}");
        assert_eq!(folder(cx, &fx, new), "work/assets", "{case}");
        assert_side(cx, &fx, (new, old), side, &case);
        let box_ = frame(cx, &fx, new);
        assert_same_box(highlight, box_, &case);
        assert_eq!(disk(&fx), before, "{case}: nothing moves on disk");
        assert!(
            cx.update(|cx| !cx.has_active_drag()),
            "{case}: the drag is over"
        );
    }

    let fx = fixture(cx);
    run(cx, &fx, CommandId::MillerLayers1);
    let from = miller_entry(cx, &fx, "work/assets").center();
    let to = pane_column(cx, &fx).center();
    hold(cx, &fx, from, to);
    assert_eq!(lit(cx, &fx), None, "the middle keeps its own use");
    release(cx, &fx, to);
    assert_eq!(panes(cx, &fx).len(), 1);
    assert!(fx.root.join("work/proj/assets").is_dir(), "moved in");
    assert!(!fx.root.join("work/assets").exists());
}

#[gpui_kit::test]
fn an_unfocused_tab_moves_into_a_new_pane_with_its_live_pane(cx: &mut TestAppContext) {
    for side in SIDES {
        let fx = fixture_without_controls(cx);
        let case = format!("{side:?}");
        let windows = cx.windows().len();
        let old = active(cx, &fx);
        open_tab(cx, &fx, "docs");
        let moving = active(cx, &fx);
        let entity = fx.ws.read_with(cx, |ws, _| ws.active_pane());
        // A third tab keeps the strip, so the panes' area, as it was.
        open_tab(cx, &fx, "work/other");
        show_tab(cx, &fx, 0);
        assert_eq!(active(cx, &fx), old);

        let to = edge(pane_column(cx, &fx), side, 24.);
        hold_tab(cx, &fx, 1, to);
        let highlight = lit(cx, &fx).unwrap_or_else(|| panic!("{case}: lit"));
        assert_eq!(tab_count(cx, &fx), 3, "{case}: nothing moves yet");
        release(cx, &fx, to);

        assert_eq!(tab_count(cx, &fx), 2, "{case}: it left the strip");
        assert_eq!(cx.windows().len(), windows, "{case}: no window");
        assert_eq!(panes(cx, &fx).len(), 2, "{case}");
        assert_side(cx, &fx, (moving, old), side, &case);
        let box_ = frame(cx, &fx, moving);
        assert_same_box(highlight, box_, &case);
        let now = fx.ws.read_with(cx, |ws, _| ws.active_pane());
        assert_eq!(now, entity, "{case}: the same live pane");
        assert_eq!(folder(cx, &fx, moving), "docs", "{case}");
        let reopen = cx.update(|cx| AppState::get(cx).closed_tabs.is_empty());
        assert!(reopen, "{case}: moved, not closed");
    }
}

#[gpui_kit::test]
fn a_tab_dropped_in_the_middle_is_still_a_window(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_tab(cx, &fx, "docs");
    show_tab(cx, &fx, 0);
    let to = pane_column(cx, &fx).center();
    hold_tab(cx, &fx, 1, to);
    assert_eq!(lit(cx, &fx), None);
    release(cx, &fx, to);
    assert_eq!(tab_count(cx, &fx), 1);
    assert_eq!(panes(cx, &fx).len(), 1);
    assert_eq!(cx.windows().len(), 2, "a window of its own");
}

fn active_tab(cx: &mut TestAppContext, fx: &Fixture) -> usize {
    fx.ws.read_with(cx, |ws, _| ws.workspace().active_index())
}

/// Pulled off, the active tab shows the tab behind it, which it then joins
/// (#2401): the right neighbour, or the left one for the last tab.
#[gpui_kit::test]
fn the_active_tab_opens_beside_the_tab_behind_it(cx: &mut TestAppContext) {
    for (dragged, behind) in [(0, 1), (1, 2), (2, 1)] {
        for side in SIDES {
            let fx = fixture_without_controls(cx);
            let case = format!("tab {dragged}, {side:?}");
            open_tab(cx, &fx, "docs");
            open_tab(cx, &fx, "work/other");
            show_tab(cx, &fx, behind);
            let old = active(cx, &fx);
            show_tab(cx, &fx, dragged);
            let moving = active(cx, &fx);
            let entity = fx.ws.read_with(cx, |ws, _| ws.active_pane());

            let to = edge(pane_column(cx, &fx), side, 24.);
            hold_tab(cx, &fx, dragged, to);
            assert_eq!(active_tab(cx, &fx), behind, "{case}: the tab behind shows");
            assert_eq!(tab_count(cx, &fx), 3, "{case}: nothing moves yet");
            let highlight = lit(cx, &fx).unwrap_or_else(|| panic!("{case}: lit"));
            release(cx, &fx, to);

            assert_eq!(tab_count(cx, &fx), 2, "{case}: it left the strip");
            assert_eq!(cx.windows().len(), 1, "{case}: no window");
            assert_eq!(panes(cx, &fx).len(), 2, "{case}");
            assert_side(cx, &fx, (moving, old), side, &case);
            let box_ = frame(cx, &fx, moving);
            assert_same_box(highlight, box_, &case);
            let now = fx.ws.read_with(cx, |ws, _| ws.active_pane());
            assert_eq!(now, entity, "{case}: the same live pane");
            cx.update_window(fx.handle, |_, w, _| w.remove_window())
                .unwrap();
        }
    }
}

/// A drag that leaves the active tab in its window leaves it in front.
#[gpui_kit::test]
fn the_active_tab_comes_back_when_its_drag_comes_to_nothing(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let first = active(cx, &fx);
    open_tab(cx, &fx, "docs");
    let docs = active(cx, &fx);
    let to = edge(pane_column(cx, &fx), Side::Left, 24.);

    hold_tab(cx, &fx, 1, to);
    assert_eq!(active(cx, &fx), first);
    cx.simulate_keystrokes(fx.handle, "escape");
    settle(cx, &fx);
    assert_eq!((lit(cx, &fx), active(cx, &fx)), (None, docs), "Escape");
    release(cx, &fx, to);
    assert_eq!((active(cx, &fx), tab_count(cx, &fx)), (docs, 2), "Escape");

    // Off the strip, and back onto it before the first tab.
    let home = find(cx, &fx, ("tab", 0usize)).unwrap();
    let before = point(home.left() + px(12.), home.center().y);
    hold_tab(cx, &fx, 1, to);
    move_to(cx, &fx, to, before);
    release(cx, &fx, before);
    assert_eq!(active(cx, &fx), docs, "back on the strip");
    assert_eq!(active_tab(cx, &fx), 0, "where it was dropped");
    assert_eq!((tab_count(cx, &fx), cx.windows().len()), (2, 1));

    // Its session names it too.
    let saved = cx.update(|cx| AppState::get(cx).store.session[0].active_tab);
    assert_eq!(saved, 0);
}

/// On Wayland the compositor takes over a drag that leaves the window, and
/// hands it back when it returns: the tab behind shows throughout.
#[gpui_kit::test]
fn the_tab_behind_stays_while_the_active_tab_is_dragged_out_and_back(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.set_start_external_drag_result(fx.handle, true);
    let first = active(cx, &fx);
    open_tab(cx, &fx, "docs");
    let docs = active(cx, &fx);
    let area = pane_column(cx, &fx);
    let to = edge(area, Side::Left, 24.);
    let send = |cx: &mut TestAppContext, e: FileDropEvent| {
        cx.update_window(fx.handle, |_, w, cx| {
            w.dispatch_event(PlatformInput::FileDrop(e), cx)
        })
        .unwrap();
        settle(cx, &fx);
    };

    let outside = point(area.center().x, px(-40.));
    hold_tab(cx, &fx, 1, outside);
    assert!(!cx.update(|cx| cx.has_active_drag()), "the compositor's");
    assert_eq!(active(cx, &fx), first, "outside");
    for _ in 0..2 {
        send(
            cx,
            FileDropEvent::Entered {
                position: to,
                paths: Default::default(),
            },
        );
        assert_eq!(active(cx, &fx), first, "back");
        assert!(lit(cx, &fx).is_some(), "the edge lights");
        send(cx, FileDropEvent::Exited);
        assert_eq!(active(cx, &fx), first, "outside again");
    }
    send(
        cx,
        FileDropEvent::Entered {
            position: to,
            paths: Default::default(),
        },
    );
    send(cx, FileDropEvent::Submit { position: to });
    send(cx, FileDropEvent::Ended);
    assert_eq!(panes(cx, &fx), [docs, first]);
    assert_eq!((tab_count(cx, &fx), cx.windows().len()), (1, 1));
}

#[gpui_kit::test]
fn the_active_tab_dropped_in_the_middle_is_still_a_window(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let first = active(cx, &fx);
    open_tab(cx, &fx, "docs");
    let to = pane_column(cx, &fx).center();
    hold_tab(cx, &fx, 1, to);
    assert_eq!(lit(cx, &fx), None);
    release(cx, &fx, to);
    assert_eq!((tab_count(cx, &fx), cx.windows().len()), (1, 2));
    assert_eq!(panes(cx, &fx), [first]);
}

// ── Splits ───────────────────────────────────────────────────────────────

#[gpui_kit::test]
fn only_the_pane_under_the_pointer_divides(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::SplitRight);
    let [left, right] = panes(cx, &fx)[..] else {
        panic!("two panes")
    };
    assert_eq!(active(cx, &fx), right);
    let untouched = frame(cx, &fx, right);
    let from = bookmark(cx, &fx);
    // The unfocused pane: the drop goes where the pointer is.
    let to = edge(frame(cx, &fx, left), Side::Down, 90.);
    hold(cx, &fx, from, to);
    let highlight = lit(cx, &fx).expect("lit");
    release(cx, &fx, to);

    let new = active(cx, &fx);
    assert_eq!(panes(cx, &fx), [left, new, right]);
    assert_eq!(folder(cx, &fx, new), "docs");
    assert_side(cx, &fx, (new, left), Side::Down, "in the left pane");
    let box_ = frame(cx, &fx, new);
    assert_same_box(highlight, box_, "in the left pane");
    let after = frame(cx, &fx, right);
    assert_same_box(untouched, after, "the other pane");
}

#[gpui_kit::test]
fn a_split_tab_brings_all_its_panes_in_their_layout(cx: &mut TestAppContext) {
    let fx = fixture_without_controls(cx);
    let old = active(cx, &fx);
    open_tab(cx, &fx, "docs");
    run(cx, &fx, CommandId::SplitDown);
    let [upper, lower] = panes(cx, &fx)[..] else {
        panic!("two panes")
    };
    // A third tab keeps the strip, so the panes' area, as it was.
    open_tab(cx, &fx, "work/other");
    show_tab(cx, &fx, 0);
    let to = edge(pane_column(cx, &fx), Side::Right, 24.);
    hold_tab(cx, &fx, 1, to);
    let highlight = lit(cx, &fx).expect("lit");
    release(cx, &fx, to);

    assert_eq!(tab_count(cx, &fx), 2);
    assert_eq!(panes(cx, &fx), [old, upper, lower]);
    assert_side(cx, &fx, (lower, upper), Side::Down, "their layout");
    let both = frame(cx, &fx, upper).union(&frame(cx, &fx, lower));
    assert_same_box(highlight, both, "the whole tab");
}

/// Ctrl+Shift+T after the move puts back a pane the moved tab had closed.
#[gpui_kit::test]
fn a_pane_closed_in_the_moved_tab_still_reopens_there(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let old = active(cx, &fx);
    open_tab(cx, &fx, "docs");
    let kept = active(cx, &fx);
    run(cx, &fx, CommandId::SplitDown);
    run(cx, &fx, CommandId::ClosePane);
    show_tab(cx, &fx, 0);
    let to = edge(pane_column(cx, &fx), Side::Left, 24.);
    hold_tab(cx, &fx, 1, to);
    release(cx, &fx, to);
    assert_eq!(panes(cx, &fx), [kept, old]);
    run(cx, &fx, CommandId::RestoreClosedTab);
    let back = active(cx, &fx);
    assert_eq!(panes(cx, &fx), [kept, back, old]);
    assert_eq!(folder(cx, &fx, back), "docs");
}

// ── One highlight, and only while it means something ─────────────────────

#[gpui_kit::test]
fn escape_and_a_release_elsewhere_change_nothing(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_tab(cx, &fx, "docs");
    show_tab(cx, &fx, 0);
    run(cx, &fx, CommandId::MillerLayers1);
    let before = (disk(&fx), panes(cx, &fx));
    let to = edge(pane_column(cx, &fx), Side::Right, 24.);
    let sources = [
        bookmark(cx, &fx),
        miller_entry(cx, &fx, "work/assets").center(),
        find(cx, &fx, ("tab", 1usize)).unwrap().center(),
    ];
    for from in sources {
        hold(cx, &fx, from, to);
        assert!(lit(cx, &fx).is_some(), "lit from {from:?}");
        cx.simulate_keystrokes(fx.handle, "escape");
        settle(cx, &fx);
        assert_eq!((lit(cx, &fx), glow(cx, &fx)), (None, None), "Escape");
        release(cx, &fx, to);
        assert_eq!((disk(&fx), panes(cx, &fx)), before);
        assert_eq!((tab_count(cx, &fx), cx.windows().len()), (2, 1));

        // Out over the status bar, where nothing takes any of them.
        if from == sources[2] {
            continue;
        }
        let status = point(to.x, px(799.));
        hold(cx, &fx, from, to);
        move_to(cx, &fx, to, status);
        assert_eq!((lit(cx, &fx), glow(cx, &fx)), (None, None), "off the pane");
        release(cx, &fx, status);
        assert_eq!((disk(&fx), panes(cx, &fx)), before);
    }
}

/// A folder's own row, a Miller column's space and a breadcrumb still take
/// an entry near an edge, and then the edge is dark.
#[gpui_kit::test]
fn a_folder_under_the_pointer_wins_over_the_edge(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::MillerLayers1);
    let pane = active(cx, &fx);
    let from = miller_entry(cx, &fx, "work/assets").center();
    let row = {
        let path = common::wire(&fx.root.join("work/proj/src"));
        named(cx, &fx, format!("entry-{path}"))
    };
    let other = miller_entry(cx, &fx, "work/other");
    let column = named(cx, &fx, format!("miller-col-{pane}-0"));
    let targets = [
        edge(other, Side::Left, 8.),
        point(row.left() + px(20.), row.center().y),
        // Past the strip at its left, the column's space is its folder's.
        point(column.left() + px(40.), column.bottom() - px(100.)),
    ];
    for at in targets {
        hold(cx, &fx, from, at);
        assert_eq!(lit(cx, &fx), None, "dark at {at:?}");
        cx.simulate_keystrokes(fx.handle, "escape");
        settle(cx, &fx);
        release(cx, &fx, at);
    }
    // Its own row refuses it, and is no edge either.
    let own = edge(miller_entry(cx, &fx, "work/assets"), Side::Left, 8.);
    let before = disk(&fx);
    hold(cx, &fx, from, own);
    assert_eq!(lit(cx, &fx), None);
    release(cx, &fx, own);
    assert_eq!(disk(&fx), before);
    assert_eq!(panes(cx, &fx).len(), 1);

    hold(cx, &fx, from, targets[0]);
    release(cx, &fx, targets[0]);
    assert!(
        fx.root.join("work/other/assets").is_dir(),
        "the row took it"
    );
    assert_eq!(panes(cx, &fx).len(), 1);
}

#[gpui_kit::test]
fn a_breadcrumb_takes_a_folder_before_the_top_edge(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::MillerLayers1);
    let crumb = named(cx, &fx, "crumb-0".into());
    let from = miller_entry(cx, &fx, "work/assets").center();
    hold(cx, &fx, from, crumb.center());
    assert_eq!(lit(cx, &fx), None);
}

/// Files, and more than one folder, are never opened by an edge: they move
/// into the pane's folder as before.
#[gpui_kit::test]
fn only_a_lone_folder_opens(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let entry = |cx: &mut TestAppContext, rel: &str| {
        let path = common::wire(&fx.root.join(rel));
        let row = named(cx, &fx, format!("entry-{path}"));
        point(row.left() + px(120.), row.center().y)
    };
    let to = edge(pane_column(cx, &fx), Side::Down, 24.);
    let from = entry(cx, "work/proj/notes.txt");
    hold(cx, &fx, from, to);
    assert_eq!(lit(cx, &fx), None, "a file");
    release(cx, &fx, to);

    let from = entry(cx, "work/proj/src");
    hold(cx, &fx, from, to);
    assert!(lit(cx, &fx).is_some(), "a folder of the list");
    cx.simulate_keystrokes(fx.handle, "escape");
    settle(cx, &fx);
    release(cx, &fx, to);

    run(cx, &fx, CommandId::SelectAll);
    hold(cx, &fx, from, to);
    assert_eq!(lit(cx, &fx), None, "a folder and a file");
    release(cx, &fx, to);
    assert_eq!(panes(cx, &fx).len(), 1);
}

#[gpui_kit::test]
fn a_file_picker_never_splits(cx: &mut TestAppContext) {
    let first = fixture(cx);
    let request = PickerRequest {
        folder: Some(common::wire(&first.root.join("work/proj"))),
        ..Default::default()
    };
    let (_answer, handle) = cx
        .update(|cx| ui::open_file_picker(request, None, cx))
        .expect("a picker");
    let ws = cx.update(|cx| ui::workspace_of(handle, cx)).unwrap();
    let fx = Fixture {
        handle,
        ws,
        ..first
    };
    settle(cx, &fx);
    let from = bookmark(cx, &fx);
    let to = edge(pane_column(cx, &fx), Side::Right, 24.);
    hold(cx, &fx, from, to);
    assert_eq!(lit(cx, &fx), None);
    release(cx, &fx, to);
    assert_eq!(panes(cx, &fx).len(), 1);
}

// ── A pane onto another (#2466) ──────────────────────────────────────────

/// What a pane is dragged by.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Grip {
    /// The address bar's empty part.
    Bar,
    /// The current folder's breadcrumb, in the bar.
    Crumb,
    Title,
}

/// A window whose tab has two panes side by side, on work/proj and docs,
/// with the address bar or the title showing.
fn two_panes(cx: &mut TestAppContext, layout: &str, grip: Grip) -> (Fixture, PaneId, PaneId) {
    let fx = fixture_with(cx, |s| {
        s.layout_theme = layout.into();
        s.show_address_bar = grip != Grip::Title;
    });
    run(cx, &fx, CommandId::SplitRight);
    let [left, right] = panes(cx, &fx)[..] else {
        panic!("two panes")
    };
    let docs = common::wire(&fx.root.join("docs"));
    cx.dispatch_action(fx.handle, NavigateTo(docs));
    settle(cx, &fx);
    (fx, left, right)
}

/// The breadcrumbs drawn in `area`, in their order.
fn crumbs(w: &gpui_kit::Window, area: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
    let named = |i| w.find_all(SharedString::from(format!("crumb-{i}")));
    let all = (0..20).flat_map(named).map(|c| c.bounds());
    all.filter(|b| area.contains(&b.center())).collect()
}

/// Where `grip` of `pane` is: the first one drawn inside its box.
fn grip_at(cx: &mut TestAppContext, fx: &Fixture, pane: PaneId, grip: Grip) -> Point<Pixels> {
    if grip == Grip::Title {
        let id = ElementId::from(SharedString::from(format!("pane-title-{pane}")));
        if let Some(title) = find(cx, fx, id) {
            return title.center();
        }
    }
    let name = folder(cx, fx, pane);
    let name = name.rsplit('/').next().unwrap().to_string();
    let area = match find(cx, fx, SharedString::from(format!("pane-slot-{pane}"))) {
        Some(slot) => slot,
        None => frame(cx, fx, pane),
    };
    cx.update_window(fx.handle, |_, w, _| match grip {
        Grip::Bar => {
            let bars = w.find_all("breadcrumbs");
            let bar = bars.iter().map(|b| b.bounds());
            let bar = { bar }.find(|b| area.contains(&b.center())).expect("a bar");
            point(bar.right() - px(16.), bar.center().y)
        }
        Grip::Crumb => crumbs(w, area).last().expect("a crumb").center(),
        // A framed layout's title is a text in its frame.
        Grip::Title => gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.text() == name && area.contains(&t.bounds().center()))
            .map(|t| t.bounds().center())
            .min_by(|a, b| a.y.partial_cmp(&b.y).unwrap())
            .expect("its name"),
    })
    .unwrap()
}

/// The box of `pane` with its title, whatever the layout.
fn whole_box(cx: &mut TestAppContext, fx: &Fixture, pane: PaneId) -> Bounds<Pixels> {
    let slot = SharedString::from(format!("pane-slot-{pane}"));
    match find(cx, fx, slot) {
        Some(slot) => slot,
        None => frame(cx, fx, pane),
    }
}

/// Dragged by its address bar, a breadcrumb in it or its title, a pane goes
/// to the side of the other the pointer is nearest to, whole, into the box
/// that was lit.
#[gpui_kit::test]
fn a_pane_moves_beside_another_by_its_bar_or_title(cx: &mut TestAppContext) {
    let layouts = [
        DEFAULT_ID,
        FLOATING_ISLANDS_ID,
        "soft-cards",
        TERMINAL_ID,
        "bevel",
    ];
    for layout in layouts {
        for grip in [Grip::Bar, Grip::Crumb, Grip::Title] {
            for side in [Side::Right, Side::Up, Side::Down] {
                let (fx, left, right) = two_panes(cx, layout, grip);
                let case = format!("{layout}, {grip:?}, {side:?}");
                let entity = fx
                    .ws
                    .read_with(cx, |ws, _| ws.pane(left).unwrap().entity_id());
                let from = grip_at(cx, &fx, left, grip);
                let to = edge(whole_box(cx, &fx, right), side, 90.);
                hold(cx, &fx, from, to);
                let highlight = lit(cx, &fx).unwrap_or_else(|| panic!("{case}: lit"));
                assert_eq!(panes(cx, &fx), [left, right], "{case}: nothing moves yet");
                let cursor = cx.update(|cx| cx.active_drag_cursor_style());
                assert_eq!(cursor, Some(CursorStyle::Arrow), "{case}: allowed there");
                release(cx, &fx, to);

                assert_side(cx, &fx, (left, right), side, &case);
                let now = whole_box(cx, &fx, left);
                assert_same_box(highlight, now, &case);
                assert_eq!(panes(cx, &fx).len(), 2, "{case}");
                let same = fx
                    .ws
                    .read_with(cx, |ws, _| ws.pane(left).unwrap().entity_id());
                assert_eq!(same, entity, "{case}: the same live pane");
                assert_eq!(folder(cx, &fx, left), "work/proj", "{case}");
                assert_eq!(folder(cx, &fx, right), "docs", "{case}");
                assert_eq!((lit(cx, &fx), glow(cx, &fx)), (None, None), "{case}");
                assert!(cx.update(|cx| !cx.has_active_drag()), "{case}: over");
                assert_eq!(fx.ws.read_with(cx, |ws, cx| ws.address_field(cx)), None);
                let saved = cx.update(|cx| {
                    let tab = &AppState::get(cx).store.session[0].tabs[0];
                    let leaves = tab.layout.leaves();
                    leaves.iter().map(|p| p.path.clone()).collect::<Vec<_>>()
                });
                let first = if side == Side::Up {
                    "work/proj"
                } else {
                    "docs"
                };
                let first = common::wire(&fx.root.join(first));
                assert_eq!(saved[0], first, "{case}: the session has the move");
                cx.update_window(fx.handle, |_, w, _| w.remove_window())
                    .unwrap();
            }
        }
    }
}

/// Of three panes, the one that leaves gives its room to its neighbour. The
/// light is on the half of the pane under the pointer.
#[gpui_kit::test]
fn a_pane_moves_out_of_a_nested_split(cx: &mut TestAppContext) {
    let (fx, left, right) = two_panes(cx, FLOATING_ISLANDS_ID, Grip::Bar);
    run(cx, &fx, CommandId::SplitDown);
    let [_, upper, lower] = panes(cx, &fx)[..] else {
        panic!("three panes")
    };
    assert_eq!(upper, right);
    let tall = frame(cx, &fx, left);
    let from = grip_at(cx, &fx, lower, Grip::Bar);
    let to = edge(tall, Side::Left, 60.);
    hold(cx, &fx, from, to);
    let highlight = lit(cx, &fx).expect("lit");
    release(cx, &fx, to);
    assert_eq!(panes(cx, &fx), [lower, left, upper]);
    assert_side(cx, &fx, (lower, left), Side::Left, "nested");
    let now = frame(cx, &fx, lower);
    assert_same_box(highlight, now, "nested");
    assert!(highlight.contains(&to), "{highlight:?} at {to:?}");
    let grown = frame(cx, &fx, upper);
    assert_eq!(grown.size.height, tall.size.height, "it has the column");

    // And back under it: its old place.
    let from = grip_at(cx, &fx, lower, Grip::Crumb);
    let to = edge(grown, Side::Down, 60.);
    hold(cx, &fx, from, to);
    let highlight = lit(cx, &fx).expect("lit");
    release(cx, &fx, to);
    assert_eq!(panes(cx, &fx), [left, upper, lower]);
    let now = frame(cx, &fx, lower);
    assert_same_box(highlight, now, "back");
}

/// Over itself a pane goes above or below the one that takes its room, into
/// the box that was lit.
#[gpui_kit::test]
fn a_pane_held_over_itself_moves_above_or_below(cx: &mut TestAppContext) {
    for layout in [DEFAULT_ID, FLOATING_ISLANDS_ID, TERMINAL_ID] {
        for side in [Side::Up, Side::Down] {
            let (fx, left, right) = two_panes(cx, layout, Grip::Bar);
            let case = format!("{layout}, {side:?}");
            let from = grip_at(cx, &fx, right, Grip::Bar);
            let own = whole_box(cx, &fx, right);
            let to = point(own.center().x, edge(own, side, 90.).y);
            hold(cx, &fx, from, to);
            let highlight = lit(cx, &fx).unwrap_or_else(|| panic!("{case}: lit"));
            assert!(highlight.size.width > own.size.width * 1.5, "{case}: wide");
            let cursor = cx.update(|cx| cx.active_drag_cursor_style());
            assert_eq!(cursor, Some(CursorStyle::Arrow), "{case}: allowed");
            release(cx, &fx, to);
            assert_side(cx, &fx, (right, left), side, &case);
            assert_same_box(highlight, whole_box(cx, &fx, right), &case);
            cx.update_window(fx.handle, |_, w, _| w.remove_window())
                .unwrap();
        }
    }

    // Beside two others, it goes below them both.
    let (fx, left, right) = two_panes(cx, FLOATING_ISLANDS_ID, Grip::Bar);
    run(cx, &fx, CommandId::SplitDown);
    let lower = panes(cx, &fx)[2];
    let from = grip_at(cx, &fx, left, Grip::Bar);
    let to = edge(frame(cx, &fx, left), Side::Down, 40.);
    hold(cx, &fx, from, to);
    let highlight = lit(cx, &fx).expect("lit");
    release(cx, &fx, to);
    assert_eq!(panes(cx, &fx), [right, lower, left]);
    assert_same_box(highlight, frame(cx, &fx, left), "nested");
    assert_eq!(highlight.size.width, pane_column(cx, &fx).size.width);
}

/// Next to the line between two panes, as anywhere on them, the lower part of
/// either is the bottom and the upper the top: over the other pane or over
/// itself the pointer need not go near the edge. At the far edge of either, it
/// is for that side.
#[gpui_kit::test]
fn a_pane_moves_down_from_anywhere_low_on_the_panes(cx: &mut TestAppContext) {
    let (fx, left, right) = two_panes(cx, FLOATING_ISLANDS_ID, Grip::Bar);
    let from = grip_at(cx, &fx, right, Grip::Bar);
    let (a, b) = (whole_box(cx, &fx, left), whole_box(cx, &fx, right));
    let halfway = a.center().y;
    let quarter = a.size.height / 4.;
    for x in [a.center().x, a.right() - px(16.), b.left(), b.center().x] {
        for (y, down) in [
            (halfway - quarter * 0.6, false),
            (halfway + quarter * 0.6, true),
        ] {
            hold(cx, &fx, from, point(x + px(8.), y));
            let lit = lit(cx, &fx).expect("lit");
            assert!(lit.size.width > a.size.width * 1.5, "{x}, {y}: {lit:?}");
            assert_eq!(lit.top() > halfway - px(8.), down, "{x}, {y}: {lit:?}");
            cx.simulate_keystrokes(fx.handle, "escape");
            release(cx, &fx, point(x + px(8.), y));
        }
    }
    for (area, x) in [(a, a.left() + px(8.)), (b, b.right() - px(8.))] {
        let at = point(x, halfway + quarter * 0.6);
        hold(cx, &fx, from, at);
        assert_same_box(lit(cx, &fx).expect("lit"), area, "the far edge");
        cx.simulate_keystrokes(fx.handle, "escape");
        release(cx, &fx, at);
    }
    let to = point(a.right() - px(12.), halfway + quarter * 0.6);
    hold(cx, &fx, from, to);
    release(cx, &fx, to);
    assert_side(cx, &fx, (right, left), Side::Down, "dropped");
}

/// Two panes side by side above a third: the window, then the three.
fn two_above_one(cx: &mut TestAppContext) -> (Fixture, [PaneId; 3]) {
    let (fx, below, upper) = two_panes(cx, FLOATING_ISLANDS_ID, Grip::Bar);
    // docs above work/proj, over the whole width, then split in two.
    let from = grip_at(cx, &fx, upper, Grip::Bar);
    let to = edge(whole_box(cx, &fx, below), Side::Up, 90.);
    hold(cx, &fx, from, to);
    release(cx, &fx, to);
    run(cx, &fx, CommandId::SplitRight);
    let three = panes(cx, &fx)[..].try_into().expect("three panes");
    (fx, three)
}

/// Whatever is dragged, wherever it is, what is lit is under the pointer. Off
/// the middle of a pane, where the side lit last holds a little longer.
#[gpui_kit::test]
fn what_is_lit_is_under_the_pointer(cx: &mut TestAppContext) {
    let (fx, three) = two_above_one(cx);
    let picked_up = |from: Point<Pixels>, at: Point<Pixels>| (at - from).magnitude() < 60.;
    for moved in three {
        let from = grip_at(cx, &fx, moved, Grip::Bar);
        for over in three {
            let area = whole_box(cx, &fx, over);
            for fx_ in [0.03, 0.2, 0.42, 0.6, 0.8, 0.97] {
                for fy in [0.03, 0.2, 0.42, 0.6, 0.8, 0.97] {
                    let at = area.origin + point(area.size.width * fx_, area.size.height * fy);
                    if picked_up(from, at) {
                        continue;
                    }
                    let case = format!("{moved} over {over} at {fx_}, {fy}");
                    hold(cx, &fx, from, at);
                    let lit = lit(cx, &fx).unwrap_or_else(|| panic!("{case}: lit"));
                    assert!(lit.contains(&at), "{case}: {lit:?} and {at:?}");
                    cx.simulate_keystrokes(fx.handle, "escape");
                    release(cx, &fx, at);
                }
            }
        }
    }
    assert_eq!(panes(cx, &fx), three, "nothing moved");
}

/// The gutter between two panes is no gap in what lights: a bookmark or a tab
/// let go there opens a pane, and no window.
#[gpui_kit::test]
fn the_gutter_between_panes_is_part_of_them(cx: &mut TestAppContext) {
    for tab in [false, true] {
        let fx = fixture_with(cx, |s| s.layout_theme = FLOATING_ISLANDS_ID.into());
        if tab {
            open_tab(cx, &fx, "work/assets");
            show_tab(cx, &fx, 0);
        }
        run(cx, &fx, CommandId::SplitRight);
        let old = panes(cx, &fx);
        let (a, b) = (whole_box(cx, &fx, old[0]), whole_box(cx, &fx, old[1]));
        assert!(b.left() > a.right(), "a gutter");
        let to = point((a.right() + b.left()) / 2., a.center().y);
        if tab {
            hold_tab(cx, &fx, 1, to);
        } else {
            let from = bookmark(cx, &fx);
            hold(cx, &fx, from, to);
        }
        assert!(lit(cx, &fx).is_some(), "tab: {tab}");
        release(cx, &fx, to);
        let new = active(cx, &fx);
        assert_eq!(panes(cx, &fx), [old[0], new, old[1]], "between them");
        assert_eq!(cx.windows().len(), 1, "no window");
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }
}

/// Dropped on a half of a pane, a pane from elsewhere lands on that side of
/// it, though both then grow into the room it left.
#[gpui_kit::test]
fn the_half_of_a_pane_under_the_pointer_lights(cx: &mut TestAppContext) {
    let (fx, [left, right, below]) = two_above_one(cx);
    let half = whole_box(cx, &fx, right);
    let from = grip_at(cx, &fx, below, Grip::Bar);
    let to = edge(half, Side::Down, 30.);
    hold(cx, &fx, from, to);
    let lit = lit(cx, &fx).expect("lit");
    assert_eq!((lit.left(), lit.right()), (half.left(), half.right()));
    assert_eq!(lit.bottom(), half.bottom());
    assert!((lit.size.height / half.size.height - 0.5).abs() < 0.02);
    release(cx, &fx, to);
    assert_eq!(panes(cx, &fx), [left, right, below]);
    assert_side(cx, &fx, (below, right), Side::Down, "below one");
    assert_side(cx, &fx, (below, left), Side::Right, "beside the other");
}

/// Between its top and bottom the pane next to the one dragged is a place
/// whole: dropped anywhere there, the two change places.
#[gpui_kit::test]
fn a_pane_changes_places_with_its_neighbour(cx: &mut TestAppContext) {
    for inset in [40., 200.] {
        let (fx, left, right) = two_panes(cx, FLOATING_ISLANDS_ID, Grip::Bar);
        let other = whole_box(cx, &fx, right);
        let from = grip_at(cx, &fx, left, Grip::Bar);
        let to = edge(other, Side::Left, inset);
        hold(cx, &fx, from, to);
        assert_same_box(lit(cx, &fx).expect("lit"), other, "its whole box");
        release(cx, &fx, to);
        assert_eq!(panes(cx, &fx), [right, left]);
        assert_same_box(whole_box(cx, &fx, left), other, "in its place");
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }
}

/// #2486: at an edge several panes share, a strip along it is for them all
/// together. Of two panes above a third, one can so have the whole right,
/// over itself, over the third and past the edge; further in it goes beside
/// the one pane, as before.
#[gpui_kit::test]
fn a_pane_takes_a_whole_side_of_several(cx: &mut TestAppContext) {
    let all = |cx: &mut TestAppContext, fx: &Fixture, ids: &[PaneId]| {
        let boxes: Vec<_> = ids.iter().map(|id| whole_box(cx, fx, *id)).collect();
        boxes.into_iter().reduce(|a, b| a.union(&b)).unwrap()
    };
    for (case, side) in [
        ("over itself", Side::Right),
        ("over the one below", Side::Right),
        ("past the edge", Side::Right),
        ("over the other", Side::Left),
    ] {
        let (fx, [left, right, below]) = two_above_one(cx);
        let room = all(cx, &fx, &[left, right, below]);
        let from = grip_at(cx, &fx, right, Grip::Bar);
        let to = match case {
            "over itself" => edge(whole_box(cx, &fx, right), side, 20.),
            "over the one below" => edge(whole_box(cx, &fx, below), side, 20.),
            "past the edge" => edge(whole_box(cx, &fx, right), side, -4.),
            _ => edge(whole_box(cx, &fx, left), side, 20.),
        };
        hold(cx, &fx, from, to);
        let highlight = lit(cx, &fx).unwrap_or_else(|| panic!("{case}: lit"));
        assert_eq!(highlight.size.height, room.size.height, "{case}: all of it");
        release(cx, &fx, to);
        assert_side(cx, &fx, (right, left), side, case);
        assert_side(cx, &fx, (right, below), side, case);
        assert_same_box(highlight, whole_box(cx, &fx, right), case);
        let (l, b) = (whole_box(cx, &fx, left), whole_box(cx, &fx, below));
        assert_eq!(
            (l.left(), l.right()),
            (b.left(), b.right()),
            "{case}: a column"
        );

        // There already: the same strip keeps it where it is.
        let from = grip_at(cx, &fx, right, Grip::Bar);
        let own = whole_box(cx, &fx, right);
        let to = edge(own, side, 20.);
        hold(cx, &fx, from, to);
        assert_same_box(lit(cx, &fx).expect("lit"), own, case);
        release(cx, &fx, to);
        assert_eq!(whole_box(cx, &fx, right), own, "{case}");
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }

    // Further in it is beside the one below alone.
    let (fx, [left, right, below]) = two_above_one(cx);
    let from = grip_at(cx, &fx, right, Grip::Bar);
    let to = edge(whole_box(cx, &fx, below), Side::Right, 120.);
    hold(cx, &fx, from, to);
    release(cx, &fx, to);
    assert_side(cx, &fx, (right, below), Side::Right, "beside one");
    assert_eq!(panes(cx, &fx), [left, below, right]);
    let (l, r) = (whole_box(cx, &fx, left), whole_box(cx, &fx, right));
    assert!(l.right() == r.right() && l.bottom() <= r.top());
}

/// What opens in a new pane can take a whole side too: a bookmark below two
/// panes side by side, and a tab.
#[gpui_kit::test]
fn a_new_pane_takes_a_whole_side_of_several(cx: &mut TestAppContext) {
    for tab in [false, true] {
        let fx = fixture_without_controls(cx);
        if tab {
            open_tab(cx, &fx, "work/assets");
            // A third tab keeps the strip, so the panes' area, as it was.
            open_tab(cx, &fx, "work/other");
            show_tab(cx, &fx, 0);
        }
        run(cx, &fx, CommandId::SplitRight);
        let old = panes(cx, &fx);
        let to = edge(whole_box(cx, &fx, old[0]), Side::Down, 20.);
        match tab {
            true => hold_tab(cx, &fx, 1, to),
            false => {
                let from = bookmark(cx, &fx);
                hold(cx, &fx, from, to);
            }
        }
        let highlight = lit(cx, &fx).expect("lit");
        release(cx, &fx, to);
        let new = active(cx, &fx);
        assert_eq!(panes(cx, &fx), [old[0], old[1], new], "{tab}");
        for old in &old {
            assert_side(cx, &fx, (new, *old), Side::Down, "below both");
        }
        assert_same_box(highlight, whole_box(cx, &fx, new), "where it was lit");
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }
}

/// The side a pane is on already is offered over itself: its own box lights, and a drop there changes nothing. Where it was picked
/// up, off the panes and after Escape nothing lights.
#[gpui_kit::test]
fn a_pane_can_be_dropped_where_it_is(cx: &mut TestAppContext) {
    let (fx, left, right) = two_panes(cx, DEFAULT_ID, Grip::Bar);
    let from = grip_at(cx, &fx, left, Grip::Bar);
    let (own, other) = (frame(cx, &fx, left), frame(cx, &fx, right));
    for at in [edge(own, Side::Left, 40.), edge(own, Side::Right, 40.)] {
        hold(cx, &fx, from, at);
        assert_same_box(lit(cx, &fx).expect("lit"), own, "its own box");
        let cursor = cx.update(|cx| cx.active_drag_cursor_style());
        assert_eq!(cursor, Some(CursorStyle::Arrow));
        release(cx, &fx, at);
        assert_eq!(panes(cx, &fx), [left, right]);
        assert_eq!(frame(cx, &fx, left), own);
        assert_eq!(active(cx, &fx), right, "nor is it focused");
        assert!(cx.update(|cx| !cx.has_active_drag()), "over");
    }
    let near = from + point(px(-30.), px(10.));
    for at in [near, point(other.center().x, px(799.))] {
        hold(cx, &fx, from, at);
        assert_eq!(lit(cx, &fx), None, "dark at {at:?}");
        let cursor = cx.update(|cx| cx.active_drag_cursor_style());
        assert_eq!(cursor, Some(CursorStyle::OperationNotAllowed));
        release(cx, &fx, at);
        assert_eq!(panes(cx, &fx), [left, right]);
        assert_eq!(active(cx, &fx), right, "nor is it focused");
    }
    let to = edge(other, Side::Right, 40.);
    hold(cx, &fx, from, to);
    assert!(lit(cx, &fx).is_some());
    cx.simulate_keystrokes(fx.handle, "escape");
    settle(cx, &fx);
    assert_eq!((lit(cx, &fx), glow(cx, &fx)), (None, None), "Escape");
    release(cx, &fx, to);
    assert_eq!(panes(cx, &fx), [left, right]);
}

/// The bar and its breadcrumbs still take a click, and a lone pane dragged
/// by its bar has no place to go in its own window.
#[gpui_kit::test]
fn a_click_on_the_bar_is_still_a_click(cx: &mut TestAppContext) {
    let (fx, left, _) = two_panes(cx, DEFAULT_ID, Grip::Bar);
    let bar = grip_at(cx, &fx, left, Grip::Bar);
    press(cx, &fx, bar);
    release(cx, &fx, bar);
    assert_eq!(active(cx, &fx), left);
    let editing = |cx: &mut TestAppContext| fx.ws.read_with(cx, |ws, cx| ws.address_field(cx));
    assert!(editing(cx).is_some(), "the bar edits");
    cx.simulate_keystrokes(fx.handle, "escape");
    settle(cx, &fx);

    let area = frame(cx, &fx, left);
    let all = cx.update_window(fx.handle, |_, w, _| crumbs(w, area));
    let crumb = all.unwrap().iter().rev().nth(1).expect("a parent").center();
    press(cx, &fx, crumb);
    release(cx, &fx, crumb);
    assert_eq!(folder(cx, &fx, left), "work", "the crumb opens");

    let fx = fixture(cx);
    let pane = active(cx, &fx);
    let area = pane_column(cx, &fx);
    let bar = find(cx, &fx, "breadcrumbs").unwrap();
    let from = point(bar.right() - px(16.), bar.center().y);
    hold(cx, &fx, from, area.center());
    assert_eq!(lit(cx, &fx), None, "a lone pane");
    release(cx, &fx, area.center());
    assert_eq!(panes(cx, &fx), [pane]);
}

// ── The preview to another edge (#2469) ──────────────────────────────────

/// What the preview is dragged by.
#[derive(Debug, Clone, Copy, PartialEq)]
enum PreviewGrip {
    /// The dots at its top, over a file with the info rows hidden.
    Handle,
    /// The name over a file.
    Header,
    /// Nothing selected: the whole pane.
    Empty,
    /// The title in a framed layout's border.
    Title,
}

fn with_preview(
    cx: &mut TestAppContext,
    grip: PreviewGrip,
    settings: impl FnOnce(&mut Settings),
) -> Fixture {
    let fx = fixture_with(cx, |s| {
        s.show_preview_pane = true;
        s.show_preview_info = grip == PreviewGrip::Header;
        settings(s);
    });
    if grip != PreviewGrip::Empty {
        cx.simulate_keystrokes(fx.handle, "n o");
        settle(cx, &fx);
        let empty = find(cx, &fx, "preview-empty");
        assert_eq!(empty, None, "notes.txt is previewed");
    }
    fx
}

fn preview_grip_at(cx: &mut TestAppContext, fx: &Fixture, grip: PreviewGrip) -> Point<Pixels> {
    let id = match grip {
        PreviewGrip::Handle => "preview-move",
        PreviewGrip::Header => "preview-header",
        PreviewGrip::Empty => "preview-empty",
        PreviewGrip::Title => {
            let texts = cx.update_window(fx.handle, |_, w, _| {
                let texts = gpui_kit::base::test_support::texts(w);
                let title = texts.into_iter().find(|t| t.text() == "Preview");
                title.map(|t| t.bounds().center())
            });
            return texts.unwrap().expect("its title");
        }
    };
    let grip = find(cx, fx, id).unwrap_or_else(|| panic!("{id} drawn"));
    grip.center()
}

/// The preview's whole box, its frame with it.
fn preview_box(cx: &mut TestAppContext, fx: &Fixture) -> Bounds<Pixels> {
    let framed = find(cx, fx, "preview-box");
    framed.or_else(|| find(cx, fx, "preview-dock")).unwrap()
}

/// The room the preview shares with the panes.
fn dock_room(cx: &mut TestAppContext, fx: &Fixture) -> Bounds<Pixels> {
    let main = find(cx, fx, "main-content").unwrap();
    let column = pane_column(cx, fx);
    column.union(&preview_box(cx, fx)).intersect(&main)
}

fn position(cx: &mut TestAppContext) -> String {
    cx.update(|cx| AppState::get(cx).settings.preview_pane_position.clone())
}

fn preview_side(dock: &str) -> Side {
    match dock {
        "right" => Side::Right,
        "bottom" => Side::Down,
        _ => Side::Up,
    }
}

/// Carries the preview from `from` to each other dock and drops it there:
/// it lands in the box that was lit, and its position is saved.
fn assert_docks(cx: &mut TestAppContext, fx: &Fixture, grip: PreviewGrip, case: &str) {
    for dock in ["bottom", "top", "right", "top", "bottom", "right"] {
        let case = format!("{case}, {grip:?} to {dock}");
        let (before, tab) = (position(cx), panes(cx, fx));
        let from = preview_grip_at(cx, fx, grip);
        let to = edge(dock_room(cx, fx), preview_side(dock), 30.);
        hold(cx, fx, from, to);
        let highlight = lit(cx, fx).unwrap_or_else(|| panic!("{case}: lit"));
        assert_eq!(position(cx), before, "{case}: nothing moves yet");
        let cursor = cx.update(|cx| cx.active_drag_cursor_style());
        assert_eq!(cursor, Some(CursorStyle::Arrow), "{case}: allowed there");
        release(cx, fx, to);

        assert_eq!(position(cx), dock, "{case}");
        let (landed, files) = (preview_box(cx, fx), pane_column(cx, fx));
        assert_same_box(highlight, landed, &case);
        let beyond = match preview_side(dock) {
            Side::Right => landed.left() >= files.right(),
            Side::Down => landed.top() >= files.bottom(),
            _ => landed.bottom() <= files.top(),
        };
        assert!(beyond, "{case}: {landed:?} beside {files:?}");
        assert_eq!(panes(cx, fx), tab, "{case}: no pane opens");
        assert_eq!((lit(cx, fx), glow(cx, fx)), (None, None), "{case}");
        assert!(cx.update(|cx| !cx.has_active_drag()), "{case}: over");
    }
}

#[gpui_kit::test]
fn the_preview_docks_at_the_edge_it_is_dragged_to(cx: &mut TestAppContext) {
    let layouts = [
        DEFAULT_ID,
        FLOATING_ISLANDS_ID,
        "soft-cards",
        TERMINAL_ID,
        "bevel",
    ];
    for layout in layouts {
        let framed = [TERMINAL_ID, "bevel"].contains(&layout);
        let grips = [PreviewGrip::Handle, PreviewGrip::Header, PreviewGrip::Empty];
        let title = framed.then_some(PreviewGrip::Title);
        for grip in grips.into_iter().chain(title) {
            let fx = with_preview(cx, grip, |s| s.layout_theme = layout.into());
            assert_docks(cx, &fx, grip, layout);
            cx.update_window(fx.handle, |_, w, _| w.remove_window())
                .unwrap();
        }
    }
}

/// Zoomed, over a split and taller than the file list lets it be, it still
/// lands in the lit box.
#[gpui_kit::test]
fn a_tall_preview_docks_in_the_box_that_was_lit(cx: &mut TestAppContext) {
    for layout in [DEFAULT_ID, FLOATING_ISLANDS_ID, TERMINAL_ID] {
        let fx = with_preview(cx, PreviewGrip::Handle, |s| {
            s.layout_theme = layout.into();
            s.zoom_level = 140.;
            s.preview_pane_height = 600.;
        });
        run(cx, &fx, CommandId::SplitDown);
        cx.simulate_keystrokes(fx.handle, "n o");
        settle(cx, &fx);
        assert_docks(cx, &fx, PreviewGrip::Handle, layout);
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }
}

/// Over itself the preview goes to the edges next to its own, by its own box.
#[gpui_kit::test]
fn the_preview_held_over_itself_moves_to_the_next_edge(cx: &mut TestAppContext) {
    let fx = with_preview(cx, PreviewGrip::Handle, |_| {});
    for (dock, side) in [
        ("bottom", Side::Down),
        ("right", Side::Right),
        ("top", Side::Up),
        ("right", Side::Right),
    ] {
        let own = preview_box(cx, &fx);
        let from = preview_grip_at(cx, &fx, PreviewGrip::Handle);
        // Well along the edge from the handle, where nothing is lit yet.
        let to = match side {
            Side::Up | Side::Down => edge(own, side, 12.) + point(px(80.), px(0.)),
            Side::Left | Side::Right => edge(own, side, 12.),
        };
        hold(cx, &fx, from, to);
        let highlight = lit(cx, &fx).unwrap_or_else(|| panic!("{dock}: lit"));
        release(cx, &fx, to);
        assert_eq!(position(cx), dock);
        assert_same_box(highlight, preview_box(cx, &fx), dock);
    }
}

/// The edge the preview is on is offered too, and a drop there changes
/// nothing, Auto included. Where it was picked up, off the panes and after
/// Escape nothing lights.
#[gpui_kit::test]
fn the_preview_can_be_dropped_where_it_is(cx: &mut TestAppContext) {
    let fx = with_preview(cx, PreviewGrip::Handle, |s| {
        s.preview_pane_position = "auto".into();
    });
    let own = preview_box(cx, &fx);
    let room = dock_room(cx, &fx);
    let from = preview_grip_at(cx, &fx, PreviewGrip::Handle);
    let side = find(cx, &fx, "sidebar").expect("sidebar").center();
    let beside = point(own.left() - px(20.), room.center().y);
    for at in [edge(own, Side::Right, 40.), beside] {
        hold(cx, &fx, from, at);
        assert_same_box(lit(cx, &fx).expect("lit"), own, "its own box");
        release(cx, &fx, at);
        assert_eq!(position(cx), "auto");
        assert!(cx.update(|cx| !cx.has_active_drag()), "over");
    }
    for at in [from + point(px(10.), px(30.)), side] {
        hold(cx, &fx, from, at);
        assert_eq!(lit(cx, &fx), None, "dark at {at:?}");
        let cursor = cx.update(|cx| cx.active_drag_cursor_style());
        assert_eq!(cursor, Some(CursorStyle::OperationNotAllowed));
        release(cx, &fx, at);
        assert_eq!(position(cx), "auto");
    }
    let to = edge(room, Side::Down, 40.);
    hold(cx, &fx, from, to);
    assert!(lit(cx, &fx).is_some());
    cx.simulate_keystrokes(fx.handle, "escape");
    settle(cx, &fx);
    assert_eq!((lit(cx, &fx), glow(cx, &fx)), (None, None), "Escape");
    release(cx, &fx, to);
    assert_eq!(position(cx), "auto");

    // Dropped, Auto gives way to the edge chosen.
    hold(cx, &fx, from, to);
    release(cx, &fx, to);
    assert_eq!(position(cx), "bottom");
}

/// Below a bottom dock's separator the handle leaves it its press, and full
/// screen has no handle.
#[gpui_kit::test]
fn the_preview_handle_leaves_the_separator_and_full_screen_alone(cx: &mut TestAppContext) {
    let fx = with_preview(cx, PreviewGrip::Handle, |s| {
        s.preview_pane_position = "bottom".into();
    });
    let own = preview_box(cx, &fx);
    let at = point(own.center().x, own.top() + px(1.));
    let to = point(at.x, at.y - px(50.));
    hold(cx, &fx, at, to);
    assert_eq!(lit(cx, &fx), None, "a resize");
    release(cx, &fx, to);
    assert_eq!(position(cx), "bottom");
    let grown = preview_box(cx, &fx).size.height - own.size.height;
    assert!((f32::from(grown) - 50.).abs() < 1., "{grown:?}");

    run(cx, &fx, CommandId::OpenLargePreview);
    assert_eq!(find(cx, &fx, "preview-move"), None);
}

// ── From any empty space on the preview (#2473) ──────────────────────────

const MARKDOWN: &str = "Alpha beta gamma\n\nend\n";

/// Shows `name`, made of `bytes` (a folder without), in the preview.
fn previewing(cx: &mut TestAppContext, name: &str, bytes: Option<&[u8]>, info: bool) -> Fixture {
    let fx = with_preview(cx, PreviewGrip::Empty, |s| s.show_preview_info = info);
    let path = fx.root.join("docs/inner").join(name);
    match bytes {
        Some(bytes) => fs::write(&path, bytes).unwrap(),
        None => {
            for child in ["child", "other"] {
                fs::create_dir_all(path.join(child)).unwrap();
            }
        }
    }
    cx.dispatch_action(fx.handle, NavigateTo(common::wire(path.parent().unwrap())));
    settle(cx, &fx);
    cx.simulate_keystrokes(fx.handle, &name[..1]);
    settle(cx, &fx);
    assert_eq!(find(cx, &fx, "preview-empty"), None, "{name} is previewed");
    fx
}

fn picture() -> Vec<u8> {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(300, 200, image::Rgba([90, 120, 200, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    png.into_inner()
}

/// The middle of the preview's text that contains `part`.
fn preview_text(cx: &mut TestAppContext, fx: &Fixture, part: &str) -> Bounds<Pixels> {
    let own = preview_box(cx, fx);
    let texts = cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.text().contains(part) && own.contains(&t.bounds().center()))
            .map(|t| t.bounds())
            .collect::<Vec<_>>()
    });
    *texts
        .unwrap()
        .first()
        .unwrap_or_else(|| panic!("{part:?} drawn in the preview"))
}

fn selected_text(cx: &mut TestAppContext, fx: &Fixture) -> String {
    cx.update_window(fx.handle, |_, w, cx| {
        gpui_kit::base::TextSelection::selected_text(w, cx)
    })
    .unwrap()
}

fn is_fullscreen(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    fx.ws
        .read_with(cx, |ws, cx| ws.preview().read(cx).is_fullscreen())
}

/// Carries the preview from `from` to the bottom, then puts it back.
fn assert_drags(cx: &mut TestAppContext, fx: &Fixture, from: Point<Pixels>, case: &str) {
    let to = edge(dock_room(cx, fx), Side::Down, 30.);
    hold(cx, fx, from, to);
    let highlight = lit(cx, fx).unwrap_or_else(|| panic!("{case}: lit"));
    release(cx, fx, to);
    assert_eq!(position(cx), "bottom", "{case}");
    assert_same_box(highlight, preview_box(cx, fx), case);
    assert_eq!(selected_text(cx, fx), "", "{case}: selects nothing");
    assert!(!is_fullscreen(cx, fx), "{case}: clicks nothing");
    cx.update(|cx| {
        AppState::update_settings(cx, |s| s.preview_pane_position = "right".into());
    });
    settle(cx, fx);
}

/// A press at `from` moved to `to` is not the preview's drag.
fn assert_stays(
    cx: &mut TestAppContext,
    fx: &Fixture,
    from: Point<Pixels>,
    to: Point<Pixels>,
    case: &str,
) {
    let before = position(cx);
    hold(cx, fx, from, to);
    assert!(cx.update(|cx| !cx.has_active_drag()), "{case}: no drag");
    assert_eq!(lit(cx, fx), None, "{case}");
    release(cx, fx, to);
    assert_eq!(position(cx), before, "{case}");
}

/// Blank space below any file's content drags the preview, and so does
/// content with nothing to select: plain text, code, cells, a folder's rows,
/// a picture, the name and the details.
#[gpui_kit::test]
fn the_preview_drags_from_any_empty_space(cx: &mut TestAppContext) {
    let png = picture();
    let files: [(&str, Option<&[u8]>, &str); 6] = [
        ("page.md", Some(MARKDOWN.as_bytes()), ""),
        ("words.txt", Some(b"plain words"), "plain words"),
        ("code.rs", Some(b"fn main() {}"), "main"),
        ("table.csv", Some(b"name,size\nplum,3\n"), "plum"),
        ("folder", None, ""),
        ("image.png", Some(&png), ""),
    ];
    for (name, bytes, content) in files {
        for info in [false, true] {
            let fx = previewing(cx, name, bytes, info);
            let case = |at: &str| format!("{name}, info {info}, {at}");
            let area = find(cx, &fx, "preview-content").expect("content");
            let below = edge(area, Side::Down, 12.);
            assert_drags(cx, &fx, below, &case("below"));
            assert_drags(cx, &fx, edge(area, Side::Right, 3.), &case("its margin"));
            if !content.is_empty() {
                let at = preview_text(cx, &fx, content).center();
                assert_drags(cx, &fx, at, &case("on its content"));
            }
            if name == "folder" {
                let row = find(cx, &fx, ("preview-folder-row", 0usize)).expect("a row");
                assert_drags(cx, &fx, row.center(), &case("a folder's row"));
            }
            if info {
                let header = find(cx, &fx, "preview-header").unwrap().center();
                assert_drags(cx, &fx, header, &case("header"));
                let details = find(cx, &fx, "preview-info").unwrap().center();
                assert_drags(cx, &fx, details, &case("details"));
            }
            cx.update_window(fx.handle, |_, w, _| w.remove_window())
                .unwrap();
        }
    }
}

/// Text that selects still does, and beside a short line there is no text.
#[gpui_kit::test]
fn text_that_selects_keeps_its_press_and_the_space_beside_it_drags(cx: &mut TestAppContext) {
    let fx = previewing(cx, "page.md", Some(MARKDOWN.as_bytes()), false);
    let line = preview_text(cx, &fx, "Alpha beta gamma");
    let from = point(line.left() + px(2.), line.center().y);
    let to = edge(dock_room(cx, &fx), Side::Down, 30.);
    assert_stays(cx, &fx, from, to, "over the text");
    let text = selected_text(cx, &fx);
    assert!(text.contains("Alpha"), "selected {text:?}");

    let area = find(cx, &fx, "preview-content").unwrap();
    let short = preview_text(cx, &fx, "end");
    let beside = point(area.right() - px(24.), short.center().y);
    assert_drags(cx, &fx, beside, "beside a short line");
}

/// A picture's click opens it large; let go of where the preview would not
/// move, the drag that began on it is no click. Large, nothing drags.
#[gpui_kit::test]
fn a_drag_from_a_picture_is_not_its_click(cx: &mut TestAppContext) {
    let png = picture();
    let fx = previewing(cx, "image.png", Some(&png), false);
    let at = find(cx, &fx, "preview-image")
        .expect("the picture")
        .center();
    let near = at + point(px(20.), px(8.));
    hold(cx, &fx, at, near);
    assert!(cx.update(|cx| cx.has_active_drag()));
    release(cx, &fx, near);
    assert!(!is_fullscreen(cx, &fx), "a drag");
    assert_eq!(position(cx), "right");

    // A shaky click is still one.
    hold(cx, &fx, at, at + point(px(3.), px(2.)));
    release(cx, &fx, at + point(px(3.), px(2.)));
    settle(cx, &fx);
    assert!(is_fullscreen(cx, &fx), "a click");
    let area = find(cx, &fx, "preview-image-area").unwrap();
    let from = edge(area, Side::Down, 8.);
    assert_stays(cx, &fx, from, area.center(), "large");
}

/// A long text's scroll bar scrolls it.
#[gpui_kit::test]
fn the_previews_scroll_bar_keeps_its_press(cx: &mut TestAppContext) {
    let long = "a line\n".repeat(400);
    let fx = previewing(cx, "words.txt", Some(long.as_bytes()), false);
    let bar = find(cx, &fx, "preview-text-vbar").expect("its bar");
    let from = point(bar.right() - px(4.), bar.top() + px(12.));
    let top = preview_text(cx, &fx, "a line").top();
    assert_stays(cx, &fx, from, from + point(px(0.), px(120.)), "scrolls");
    let scrolled = preview_text(cx, &fx, "a line").top();
    assert!(scrolled < top, "{scrolled:?} above {top:?}");
}

// ── The highlight itself ─────────────────────────────────────────────────

/// Its box is the new pane's in every layout and zoom, Miller columns in
/// the list or in Floating Islands' own island.
#[gpui_kit::test]
fn the_highlight_is_the_new_panes_box_in_every_layout(cx: &mut TestAppContext) {
    let all = [(100., true), (100., false), (125., true), (80., true)];
    let layouts = [
        (DEFAULT_ID, 4),
        (FLOATING_ISLANDS_ID, 4),
        ("soft-cards", 1),
        (TERMINAL_ID, 1),
    ];
    for (layout, kinds) in layouts {
        for (zoom, sidebar) in all.into_iter().take(kinds) {
            for side in SIDES {
                let fx = fixture_with(cx, |s| {
                    s.layout_theme = layout.into();
                    s.zoom_level = zoom;
                    s.miller_layers = 1;
                    s.show_sidebar = sidebar;
                });
                let case = format!("{layout} at {zoom}, sidebar {sidebar}, {side:?}");
                let from = miller_entry(cx, &fx, "work/assets").center();
                let area = find(cx, &fx, "miller-island")
                    .map_or(pane_column(cx, &fx), |i| i.union(&pane_column(cx, &fx)));
                let to = edge(area, side, 12.);
                hold(cx, &fx, from, to);
                let highlight = lit(cx, &fx).unwrap_or_else(|| panic!("{case}: lit"));
                let painted = glow(cx, &fx).unwrap();
                assert_eq!(painted, (highlight, 1.), "{case}: whole at once");
                release(cx, &fx, to);
                let new = active(cx, &fx);
                assert_eq!(folder(cx, &fx, new), "work/assets", "{case}");
                let box_ = frame(cx, &fx, new);
                assert_same_box(highlight, box_, &case);
                cx.update_window(fx.handle, |_, w, _| w.remove_window())
                    .unwrap();
            }
        }
    }
}

/// A titled pane's whole box: where its title is raised, more than its frame.
fn titled_box(cx: &mut TestAppContext, fx: &Fixture, layout: &str, pane: PaneId) -> Bounds<Pixels> {
    match layout {
        DEFAULT_ID => frame(cx, fx, pane),
        _ => named(cx, fx, format!("pane-slot-{pane}")),
    }
}

/// A titled pane (#2402) splits into two that are too: the
/// highlight is the box each stands in with its title.
#[gpui_kit::test]
fn the_highlight_covers_a_titled_pane_with_its_title(cx: &mut TestAppContext) {
    for layout in [DEFAULT_ID, FLOATING_ISLANDS_ID] {
        for side in SIDES {
            let fx = fixture_with(cx, |s| {
                s.layout_theme = layout.into();
                s.show_address_bar = false;
            });
            let case = format!("{layout}, {side:?}");
            let from = bookmark(cx, &fx);
            let to = edge(pane_column(cx, &fx), side, 40.);
            hold(cx, &fx, from, to);
            let highlight = lit(cx, &fx).unwrap_or_else(|| panic!("{case}: lit"));
            release(cx, &fx, to);
            let new = active(cx, &fx);
            let slot = titled_box(cx, &fx, layout, new);
            assert_same_box(highlight, slot, &case);
            cx.update_window(fx.handle, |_, w, _| w.remove_window())
                .unwrap();
        }
    }
}

/// While a pane opens above a titled one, the part of the old pane it has not
/// taken yet reaches down to that pane's box, over the title's room.
#[gpui_kit::test]
fn a_pane_opening_above_a_titled_one_leaves_no_gap(cx: &mut TestAppContext) {
    for layout in [DEFAULT_ID, FLOATING_ISLANDS_ID] {
        let fx = fixture_with(cx, |s| {
            s.layout_theme = layout.into();
            s.show_address_bar = false;
        });
        let source = active(cx, &fx);
        let from = bookmark(cx, &fx);
        let to = edge(pane_column(cx, &fx), Side::Up, 40.);
        hold(cx, &fx, from, to);
        cx.update(|cx| cx.set_reduce_motion(false));
        let up = MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            click_count: 1,
            ..Default::default()
        };
        send(cx, &fx, up.to_platform_input());
        tick(cx, &fx, Duration::from_millis(40));
        let slot = titled_box(cx, &fx, layout, source);
        let box_top = named(cx, &fx, format!("pane-frame-{source}")).top();
        let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
        let held = quads
            .iter()
            .map(|q| common::paint::f32_bounds_scaled(q.bounds, scale))
            .filter(|b| (b.size.width - f32::from(slot.size.width)).abs() < 1.)
            .find(|b| b.top() < f32::from(slot.top()) - 1. && b.bottom() > f32::from(slot.top()));
        let held = held.unwrap_or_else(|| panic!("{layout}: the held part"));
        assert!(
            held.bottom() >= f32::from(box_top),
            "{layout}: {held:?} ends above {box_top:?}"
        );
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }
}

/// It is painted in the theme's accent, with a split pane's corners.
#[gpui_kit::test]
fn the_highlight_wears_the_layouts_corners_and_the_accent(cx: &mut TestAppContext) {
    let mut radii = Vec::new();
    for layout in [DEFAULT_ID, FLOATING_ISLANDS_ID] {
        let fx = fixture_with(cx, |s| s.layout_theme = layout.into());
        let from = bookmark(cx, &fx);
        let to = edge(pane_column(cx, &fx), Side::Right, 24.);
        hold(cx, &fx, from, to);
        let b = lit(cx, &fx).expect("lit");
        let accent = cx.update(|cx| Tokens::get(cx).c(|t| t.accent));
        let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
        // A square box's edge is painted as strips, a round one's as a border.
        let radius = quads
            .iter()
            .find(|q| {
                let edge = q.border_color == accent && q.border_widths.left.as_f32() > 0.;
                let strip = q.background.as_solid() == Some(accent);
                (edge || strip)
                    && (q.bounds.origin.x.as_f32() / scale - f32::from(b.left())).abs() < 1.
                    && (q.bounds.size.width.as_f32() / scale - f32::from(b.size.width)).abs() < 1.
            })
            .map(|q| q.corner_radii.top_left.as_f32() / scale)
            .unwrap_or_else(|| panic!("{layout}: an accent box"));
        radii.push(radius);
        release(cx, &fx, to);
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }
    assert_eq!(radii, [0., 14.]);
}

fn tick(cx: &mut TestAppContext, fx: &Fixture, time: Duration) {
    cx.executor().advance_clock(time);
    cx.update_window(fx.handle, |_, w, cx| {
        w.simulate_next_frame(cx);
        w.render_frame(cx)
    })
    .unwrap();
}

/// With motion it fades in, glides to another side while lit, and fades
/// away over the split's own reveal.
#[gpui_kit::test]
fn the_highlight_glides_between_sides_and_flows_into_the_split(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let from = bookmark(cx, &fx);
    let area = pane_column(cx, &fx);
    let (right, down) = (edge(area, Side::Right, 24.), edge(area, Side::Down, 24.));
    press(cx, &fx, from);
    cx.update(|cx| cx.set_reduce_motion(false));
    let raw = |cx: &mut TestAppContext, at: Point<Pixels>| {
        let e = MouseMoveEvent {
            position: at,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        };
        cx.update_window(fx.handle, |_, w, cx| {
            w.dispatch_event(e.to_platform_input(), cx);
            w.render_frame(cx)
        })
        .unwrap();
    };
    raw(cx, from + point(px(10.), px(0.)));
    raw(cx, right);
    let on_right = lit(cx, &fx).expect("lit");
    assert_eq!(glow(cx, &fx), Some((on_right, 0.)), "it starts unseen");
    tick(cx, &fx, GLIDE / 2);
    let (_, alpha) = glow(cx, &fx).unwrap();
    assert!(alpha > 0. && alpha < 1., "fading in: {alpha}");
    tick(cx, &fx, GLIDE);
    assert_eq!(glow(cx, &fx), Some((on_right, 1.)));

    raw(cx, down);
    let on_down = lit(cx, &fx).expect("lit");
    assert_ne!(on_right, on_down);
    tick(cx, &fx, GLIDE / 2);
    let (mid, alpha) = glow(cx, &fx).unwrap();
    assert_eq!(alpha, 1., "lit on its way");
    assert!(mid.left() < on_right.left() && mid.left() > on_down.left());
    tick(cx, &fx, GLIDE);
    assert_eq!(glow(cx, &fx), Some((on_down, 1.)));

    let e = MouseUpEvent {
        button: MouseButton::Left,
        position: down,
        modifiers: Modifiers::default(),
        click_count: 1,
    };
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(e.to_platform_input(), cx);
        w.render_frame(cx)
    })
    .unwrap();
    assert_eq!(panes(cx, &fx).len(), 2, "split at once");
    assert_eq!(glow(cx, &fx), Some((on_down, 1.)), "still lit as it opens");
    tick(cx, &fx, GLIDE / 2);
    let (_, alpha) = glow(cx, &fx).unwrap();
    assert!(alpha > 0. && alpha < 1., "fading as the pane is revealed");
    tick(cx, &fx, GLIDE);
    assert_eq!(glow(cx, &fx), None);
}

/// The panes of each tab of `ws`, by folder.
fn tabs_of(cx: &mut TestAppContext, ws: &Entity<WorkspaceView>) -> Vec<Vec<String>> {
    ws.read_with(cx, |ws, cx| {
        let folder = |id| {
            let pane = ws.pane(id).unwrap().read(cx);
            explorer_gpui::domain::paths::basename(pane.state.path()).to_string()
        };
        (ws.workspace().tabs().iter())
            .map(|t| t.panes().into_iter().map(folder).collect())
            .collect()
    })
}

/// The window beside `fx`'s, and its workspace.
fn other_window(cx: &mut TestAppContext, fx: &Fixture) -> (AnyWindowHandle, Entity<WorkspaceView>) {
    let handle = (cx.windows().into_iter())
        .find(|w| *w != fx.handle)
        .expect("a second window");
    common::settle(cx, handle, 3);
    let ws = cx
        .update(|cx| ui::workspace_of(handle, cx))
        .expect("an explorer window");
    (handle, ws)
}

/// #2536: a pane becomes a tab, or a window, of its own by command; its live
/// pane goes along, and a pane with its tab to itself is not offered a tab.
#[gpui_kit::test]
fn a_command_gives_a_pane_its_own_tab_or_window(cx: &mut TestAppContext) {
    let (fx, left, right) = two_panes(cx, FLOATING_ISLANDS_ID, Grip::Title);
    let [a, b] = [left, right].map(|p| folder(cx, &fx, p));
    let moving = active(cx, &fx);
    run(cx, &fx, CommandId::PaneToNewTab);
    assert_eq!(tab_count(cx, &fx), 2);
    assert_eq!(active_tab(cx, &fx), 1, "right after its old one, and shown");
    assert_eq!(panes(cx, &fx), [moving], "the same live pane");
    run(cx, &fx, CommandId::PaneToNewTab);
    assert_eq!(tab_count(cx, &fx), 2, "it has its tab to itself");

    run(cx, &fx, CommandId::PaneToNewWindow);
    let name = |p: &str| explorer_gpui::domain::paths::basename(p).to_string();
    let (stays, goes) = if moving == right { (a, b) } else { (b, a) };
    assert_eq!(tabs_of(cx, &fx.ws), [[name(&stays)]]);
    let (_, ws) = other_window(cx, &fx);
    assert_eq!(tabs_of(cx, &ws), [[name(&goes)]]);
}

/// #2536: the window a pane leaves keeps showing the tab it left.
#[gpui_kit::test]
fn a_pane_leaves_its_tab_showing(cx: &mut TestAppContext) {
    let (fx, left, right) = two_panes(cx, FLOATING_ISLANDS_ID, Grip::Title);
    open_tab(cx, &fx, "work/other");
    show_tab(cx, &fx, 0);
    let moving = active(cx, &fx);
    let stays = if moving == right { left } else { right };
    run(cx, &fx, CommandId::PaneToNewWindow);
    assert_eq!(cx.windows().len(), 2);
    assert_eq!(panes(cx, &fx), [stays], "not the tab after it");
}

/// #2536: the only pane of a window is not swapped for a new window, also
/// while the one beside it is still closing.
#[gpui_kit::test]
fn the_last_pane_keeps_its_window(cx: &mut TestAppContext) {
    let (fx, ..) = two_panes(cx, FLOATING_ISLANDS_ID, Grip::Title);
    let windows = cx.windows();
    cx.update(|cx| cx.set_reduce_motion(false));
    cx.dispatch_action(fx.handle, Run::keys(CommandId::ClosePane));
    assert_eq!(panes(cx, &fx).len(), 2, "still closing");
    run(cx, &fx, CommandId::PaneToNewWindow);
    assert_eq!(cx.windows(), windows, "one pane is left in one window");
    assert_eq!(panes(cx, &fx).len(), 1);
}

/// #2536: a pane let go over a window that takes no tabs stays in its split.
#[gpui_kit::test]
fn a_pane_a_window_refuses_stays_in_its_split(cx: &mut TestAppContext) {
    let (fx, left, right) = two_panes(cx, FLOATING_ISLANDS_ID, Grip::Title);
    cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(1400.), px(300.)),
                size: size(px(500.), px(400.)),
            })),
            ..Default::default()
        };
        let (picker, _) = gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| gpui_kit::Empty))
            .expect("a picker's window");
        AppState::register_non_explorer_window(picker.window_id().as_u64(), picker, true, cx);
    });
    let grip = grip_at(cx, &fx, right, Grip::Title);
    let over_it = point(px(1500.), px(400.));
    hold(cx, &fx, grip, over_it);
    release(cx, &fx, over_it);
    assert_eq!(panes(cx, &fx), [left, right]);
    assert_eq!(tab_count(cx, &fx), 1);
    assert_eq!(cx.windows().len(), 2);
}

/// #2536: a pane let go on the tab strip goes there as a tab, where the strip
/// showed it; let go on nothing in its window, it stays.
#[gpui_kit::test]
fn a_pane_dropped_on_the_tab_strip_becomes_a_tab_there(cx: &mut TestAppContext) {
    let (fx, left, right) = two_panes(cx, FLOATING_ISLANDS_ID, Grip::Title);
    let grip = grip_at(cx, &fx, right, Grip::Title);
    let sidebar = bookmark(cx, &fx);
    hold(cx, &fx, grip, sidebar);
    assert_eq!(find(cx, &fx, "tab-landing"), None);
    release(cx, &fx, sidebar);
    assert_eq!(panes(cx, &fx), [left, right], "nothing takes it there");

    let first = find(cx, &fx, ("tab", 0usize)).unwrap();
    let before = point(first.left() + px(4.), first.center().y);
    hold(cx, &fx, grip, before);
    let shown = find(cx, &fx, "tab-landing").expect("the strip shows it");
    assert_eq!(shown.size.width, first.size.width, "a whole tab");
    release(cx, &fx, before);
    assert_eq!(tab_count(cx, &fx), 2);
    assert_eq!(
        active_tab(cx, &fx),
        0,
        "in front of the tab it was held before"
    );
    assert_eq!(panes(cx, &fx), [right]);
    show_tab(cx, &fx, 1);
    assert_eq!(panes(cx, &fx), [left]);
}

// ── A pane into another tab, by its title (#2594) ─────────────────────────

/// The boxes of the tabs of `window`.
fn tab_boxes(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<Bounds<Pixels>> {
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        (0..9usize)
            .map_while(|i| w.try_find(("tab", i)).map(|t| t.bounds()))
            .collect()
    })
    .unwrap()
}

/// What the strip of `window` shows, whose tabs are at `rest` while nothing is
/// dragged: the tab that is lit, which lifts it by a pixel, and whether a gap
/// is open.
fn strip_shows(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    rest: &[Bounds<Pixels>],
) -> (Option<usize>, bool) {
    let now = tab_boxes(cx, window);
    let lit = (now.iter().zip(rest)).position(|(now, rest)| rest.top() - now.top() == px(1.));
    let gap = cx
        .update_window(window, |_, w, _| w.try_find("tab-landing").is_some())
        .unwrap();
    let slid = now.iter().zip(rest).any(|(a, b)| a.left() != b.left());
    assert!(!slid || gap, "no tab slides away from the pointer");
    (lit, gap)
}

/// Tabs on work/proj (two panes, the right one on docs/inner with things to
/// lose) and work/other. The panes, and where the right one is gripped.
fn split_and_other(cx: &mut TestAppContext) -> (Fixture, PaneId, PaneId, PaneId) {
    let (fx, left, right) = two_panes(cx, DEFAULT_ID, Grip::Bar);
    open_tab(cx, &fx, "work/other");
    let other = active(cx, &fx);
    show_tab(cx, &fx, 0);
    let pane = active(cx, &fx);
    assert_eq!(pane, right);
    fill_pane(cx, &fx, right);
    (fx, left, right, other)
}

/// On the middle of another tab's title a pane joins that tab, beside its
/// active pane and with all it had, and the tab it left closes up.
#[gpui_kit::test]
fn a_pane_let_go_on_a_tabs_title_joins_that_tab(cx: &mut TestAppContext) {
    let (fx, left, right, other) = split_and_other(cx);
    let rest = tab_boxes(cx, fx.handle);
    let grip = grip_at(cx, &fx, right, Grip::Bar);
    hold(cx, &fx, grip, rest[1].center());
    let shown = strip_shows(cx, fx.handle, &rest);
    assert_eq!(shown, (Some(1), false), "the tab lights, and no gap opens");
    assert_eq!(panes(cx, &fx), [left, right], "not before the release");

    release(cx, &fx, rest[1].center());
    assert_eq!(active_tab(cx, &fx), 1);
    assert_eq!(panes(cx, &fx), [other, right], "beside its active pane");
    assert_eq!(active(cx, &fx), right, "focused");
    assert_filled(cx, &fx, &fx.ws, "joined");
    assert_eq!(
        strip_shows(cx, fx.handle, &rest).0,
        None,
        "the light is out"
    );
    show_tab(cx, &fx, 0);
    assert_eq!(panes(cx, &fx), [left]);
}

/// The last pane of a tab takes its tab along, onto a tab that is split
/// already.
#[gpui_kit::test]
fn a_tabs_only_pane_joins_a_split_tab(cx: &mut TestAppContext) {
    let (fx, left, right, other) = split_and_other(cx);
    show_tab(cx, &fx, 1);
    let rest = tab_boxes(cx, fx.handle);
    let bar = find(cx, &fx, "breadcrumbs").expect("its bar");
    let grip = point(bar.right() - px(16.), bar.center().y);
    hold(cx, &fx, grip, rest[0].center());
    assert_eq!(strip_shows(cx, fx.handle, &rest), (Some(0), false));
    release(cx, &fx, rest[0].center());
    assert_eq!(tab_count(cx, &fx), 1, "its own tab closed");
    let mut joined = panes(cx, &fx);
    assert_eq!(active(cx, &fx), other);
    joined.sort();
    let saved = cx.read(|cx| {
        let session = &AppState::get(cx).store.session;
        session.iter().map(|w| w.tabs.len()).collect::<Vec<_>>()
    });
    assert_eq!(saved, [1], "the session has it");
    let mut all = [left, right, other];
    all.sort();
    assert_eq!(joined, all);
}

/// What is shown is what the release does, at both sides of a tab's edge, on
/// its own tab's title and on the empty strip.
#[gpui_kit::test]
fn the_strip_shows_what_letting_a_pane_go_does(cx: &mut TestAppContext) {
    // How far from the right tab's left end, which tab it joins, or where a
    // tab of its own then is.
    let cases = [
        ("inside its end", 16., Some(1), None),
        ("at its end", 12., None, Some(1)),
        ("past the tab before", -12., None, Some(1)),
        ("on its own title", -60., None, Some(1)),
    ];
    for (case, from_edge, joins, becomes) in cases {
        let (fx, left, right, other) = split_and_other(cx);
        let rest = tab_boxes(cx, fx.handle);
        let at = point(rest[1].left() + px(from_edge), rest[1].center().y);
        let grip = grip_at(cx, &fx, right, Grip::Bar);
        hold(cx, &fx, grip, at);
        let landing = find(cx, &fx, "tab-landing");
        match joins {
            Some(tab) => {
                assert_eq!(
                    strip_shows(cx, fx.handle, &rest),
                    (Some(tab), false),
                    "{case}"
                );
            }
            None => {
                assert!(landing.is_some(), "{case}: a gap");
                let now = tab_boxes(cx, fx.handle);
                assert!(
                    now.iter().zip(&rest).all(|(a, b)| a.top() == b.top()),
                    "{case}: none lit"
                );
            }
        }
        release(cx, &fx, at);
        match becomes {
            None => assert_eq!(panes(cx, &fx), [other, right], "{case}"),
            Some(tab) => {
                assert_eq!(tab_count(cx, &fx), 3, "{case}: a tab of its own");
                assert_eq!(panes(cx, &fx), [right], "{case}");
                assert_eq!(active_tab(cx, &fx), tab, "{case}: where the gap was");
            }
        }
        assert_filled(cx, &fx, &fx.ws, case);
        let all = fx.ws.read_with(cx, |ws, _| ws.workspace().all_panes());
        assert!(all.contains(&left), "{case}");
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
        drop(fx);
        cx.run_until_parked();
    }
}

/// Past the last tab it is one of its own there; Escape changes nothing.
#[gpui_kit::test]
fn a_pane_on_the_empty_strip_or_given_up(cx: &mut TestAppContext) {
    let (fx, left, right, _) = split_and_other(cx);
    let rest = tab_boxes(cx, fx.handle);
    let grip = grip_at(cx, &fx, right, Grip::Bar);
    hold(cx, &fx, grip, rest[1].center());
    cx.simulate_keystrokes(fx.handle, "escape");
    settle(cx, &fx);
    assert_eq!(strip_shows(cx, fx.handle, &rest), (None, false));
    release(cx, &fx, rest[1].center());
    assert_eq!((active_tab(cx, &fx), tab_count(cx, &fx)), (0, 2));
    assert_eq!(panes(cx, &fx), [left, right]);
    assert_filled(cx, &fx, &fx.ws, "given up");

    let empty = point(rest[1].right() + px(40.), rest[1].center().y);
    let grip = grip_at(cx, &fx, right, Grip::Bar);
    hold(cx, &fx, grip, empty);
    assert!(find(cx, &fx, "tab-landing").is_some());
    release(cx, &fx, empty);
    assert_eq!((active_tab(cx, &fx), tab_count(cx, &fx)), (2, 3));
    assert_eq!(panes(cx, &fx), [right]);
    assert_filled(cx, &fx, &fx.ws, "its own tab");
}

/// Low on a title, within reach of the panes under it, the tab alone lights.
#[gpui_kit::test]
fn a_title_and_a_pane_never_light_together(cx: &mut TestAppContext) {
    let (fx, _, right, _) = split_and_other(cx);
    let rest = tab_boxes(cx, fx.handle);
    let area = pane_column(cx, &fx);
    let grip = grip_at(cx, &fx, right, Grip::Bar);
    let low = point(rest[1].center().x, rest[1].bottom() - px(2.));
    assert!(
        area.left() < low.x && area.top() - low.y < px(12.),
        "in reach"
    );
    hold(cx, &fx, grip, low);
    assert_eq!(strip_shows(cx, fx.handle, &rest), (Some(1), false));
    assert_eq!(lit(cx, &fx), None);
}

/// On a strip with more tabs than fit, a pane joins only a title that is seen:
/// right of the tabs it is one of its own, after them all.
#[gpui_kit::test]
fn a_pane_joins_no_tab_that_is_scrolled_away(cx: &mut TestAppContext) {
    let (fx, _, right) = two_panes(cx, DEFAULT_ID, Grip::Bar);
    for _ in 0..40 {
        run(cx, &fx, CommandId::NewTab);
    }
    // Around to the first tab.
    cx.simulate_keystrokes(fx.handle, "ctrl-tab");
    settle(cx, &fx);
    let count = tab_count(cx, &fx);
    let grip = grip_at(cx, &fx, right, Grip::Bar);
    let beside = find(cx, &fx, "new-tab").unwrap().center();
    // Wherever the tabs under it are, over a few of their widths.
    for step in 0..6 {
        let at = point(beside.x + px(8. * step as f32), beside.y);
        hold(cx, &fx, grip, at);
        assert_eq!(lit(cx, &fx), None);
        cx.simulate_keystrokes(fx.handle, "escape");
        release(cx, &fx, at);
    }
    hold(cx, &fx, grip, beside);
    release(cx, &fx, beside);
    assert_eq!(tab_count(cx, &fx), count + 1, "a tab of its own");
    assert_eq!(active_tab(cx, &fx), count, "after the last");
    assert_eq!(panes(cx, &fx), [right]);
}

/// A whole tab dragged over the others still only changes places.
#[gpui_kit::test]
fn a_tab_over_a_tab_is_still_reordered(cx: &mut TestAppContext) {
    let (fx, left, right, other) = split_and_other(cx);
    let to = tab_boxes(cx, fx.handle)[1].center();
    hold_tab(cx, &fx, 0, to);
    release(cx, &fx, to);
    assert_eq!((active_tab(cx, &fx), tab_count(cx, &fx)), (1, 2));
    assert_eq!(panes(cx, &fx), [left, right]);
    show_tab(cx, &fx, 0);
    assert_eq!(panes(cx, &fx), [other]);
}

/// Another window's strip takes a pane the same way, where that window hears
/// the pointer itself (Wayland) and where this one keeps it.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn a_pane_joins_a_tab_of_another_window_by_its_title(cx: &mut TestAppContext) {
    for carried in [true, false] {
        let (fx, left, right) = two_panes(cx, DEFAULT_ID, Grip::Bar);
        fill_pane(cx, &fx, right);
        cx.set_start_external_drag_result(fx.handle, carried);
        let (other, ws) = window_beside(cx, &fx);
        let second = ws.read_with(cx, |ws, _| ws.workspace().active_pane());
        cx.dispatch_action(other, Run::keys(CommandId::NewTab));
        common::settle(cx, other, 3);
        let rest = tab_boxes(cx, other);
        let title = rest[0].center();
        let end = point(rest[0].right() - px(4.), title.y);
        let grip = grip_at(cx, &fx, right, Grip::Bar);
        let drop = |cx: &mut TestAppContext, event| {
            let event = PlatformInput::FileDrop(event);
            cx.update_window(other, |_, w, cx| w.dispatch_event(event, cx))
                .unwrap();
            common::settle(cx, other, 3);
        };
        let away = point(px(1400.), px(0.));
        if carried {
            hold(cx, &fx, grip, point(px(600.), px(900.)));
            let paths = gpui_kit::ExternalPaths(Default::default());
            drop(
                cx,
                FileDropEvent::Entered {
                    position: end,
                    paths,
                },
            );
            drop(cx, FileDropEvent::Pending { position: end });
        } else {
            hold(cx, &fx, grip, end + away);
            common::settle(cx, other, 3);
        }
        let gap = cx
            .update_window(other, |_, w, _| w.try_find("tab-landing").is_some())
            .unwrap();
        assert!(gap, "carried {carried}: between its tabs");
        if carried {
            drop(cx, FileDropEvent::Pending { position: title });
        } else {
            moved(cx, &fx, title + away, true);
            common::settle(cx, other, 3);
        }
        let shown = strip_shows(cx, other, &rest);
        assert_eq!(shown, (Some(0), false), "carried {carried}");
        if carried {
            drop(cx, FileDropEvent::Submit { position: title });
            send(cx, &fx, PlatformInput::FileDrop(FileDropEvent::Ended));
        } else {
            release(cx, &fx, title + away);
        }
        cx.run_until_parked();
        common::settle(cx, other, 3);
        let (tabs, at, now, focused) = ws.read_with(cx, |ws, _| {
            let model = ws.workspace();
            let now = model.active_tab().panes();
            (
                model.tabs().len(),
                model.active_index(),
                now,
                model.active_pane(),
            )
        });
        assert_eq!((tabs, at, now.len()), (2, 0, 2), "carried {carried}");
        assert_eq!((now[0], now[1]), (second, focused), "carried {carried}");
        assert_filled(cx, &fx, &ws, "in the other window's tab");
        assert_eq!(panes(cx, &fx), [left], "carried {carried}: it left");
        for h in [fx.handle, other] {
            let _ = cx.update_window(h, |_, w, _| w.remove_window());
        }
        cx.run_until_parked();
    }
}

/// #2536: a pane let go outside its window becomes one.
#[gpui_kit::test]
fn a_pane_dropped_outside_its_window_becomes_a_window(cx: &mut TestAppContext) {
    let (fx, left, right) = two_panes(cx, FLOATING_ISLANDS_ID, Grip::Title);
    let goes = folder(cx, &fx, right);
    let grip = grip_at(cx, &fx, right, Grip::Title);
    let outside = point(px(1500.), px(400.));
    hold(cx, &fx, grip, outside);
    release(cx, &fx, outside);
    assert_eq!(panes(cx, &fx), [left]);
    assert_eq!(tab_count(cx, &fx), 1);
    let (_, ws) = other_window(cx, &fx);
    let name = explorer_gpui::domain::paths::basename(&goes).to_string();
    assert_eq!(tabs_of(cx, &ws), [[name]]);
}

/// #2536: where the platform carries the drag between windows (Wayland), a
/// pane goes into the window it is let go over, on its strip where that shows
/// it.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn a_carried_pane_joins_the_window_it_is_dropped_on(cx: &mut TestAppContext) {
    let (fx, left, right) = two_panes(cx, FLOATING_ISLANDS_ID, Grip::Title);
    let base = |p: String| explorer_gpui::domain::paths::basename(&p).to_string();
    let [stays, goes] = [left, right].map(|p| base(folder(cx, &fx, p)));
    cx.set_start_external_drag_result(fx.handle, true);
    run(cx, &fx, CommandId::NewWindow);
    let (other, ws) = other_window(cx, &fx);
    let own = tabs_of(cx, &ws);
    let over = |cx: &mut TestAppContext, event| {
        let event = PlatformInput::FileDrop(event);
        cx.update_window(other, |_, w, cx| w.dispatch_event(event, cx))
            .unwrap();
        common::settle(cx, other, 3);
    };
    let tab = cx
        .update_window(other, |_, w, cx| {
            w.render_frame(cx);
            w.find(("tab", 0usize)).bounds()
        })
        .unwrap();
    let grip = grip_at(cx, &fx, right, Grip::Title);
    hold(cx, &fx, grip, point(px(1500.), px(400.)));
    assert_eq!(tab_count(cx, &fx), 1, "nothing splits before it lands");

    let position = point(tab.left() + px(4.), tab.center().y);
    let paths = gpui_kit::ExternalPaths(Default::default());
    over(cx, FileDropEvent::Entered { position, paths });
    over(cx, FileDropEvent::Pending { position });
    let shown = cx
        .update_window(other, |_, w, cx| {
            w.render_frame(cx);
            w.try_find("tab-landing").is_some()
        })
        .unwrap();
    assert!(shown, "the other window's strip shows it");
    over(cx, FileDropEvent::Submit { position });
    send(cx, &fx, PlatformInput::FileDrop(FileDropEvent::Ended));
    cx.run_until_parked();

    assert_eq!(tabs_of(cx, &fx.ws), [[stays]]);
    assert_eq!(tabs_of(cx, &ws), [vec![goes], own[0].clone()]);
    assert_eq!(cx.windows().len(), 2, "no window opened");
}

// ── A pane into another window's panes (#2591) ───────────────────────────

/// Another window on work/other, beside `fx`'s on the screen.
fn window_beside(
    cx: &mut TestAppContext,
    fx: &Fixture,
) -> (AnyWindowHandle, Entity<WorkspaceView>) {
    let request = ui::WindowRequest {
        path: common::wire(&fx.root.join("work/other")),
        origin: Some(point(px(1400.), px(0.))),
        ..Default::default()
    };
    let (handle, ws) = cx
        .update(|cx| ui::open_workspace_window(request, cx))
        .expect("a second window");
    common::settle(cx, handle, 3);
    (handle, ws)
}

/// The box of the one pane a window shows.
#[cfg(not(target_os = "macos"))]
fn only_pane(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Bounds<Pixels> {
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.find("pane-column").bounds()
    })
    .unwrap()
}

/// The filter [`fill_pane`] typed: its bar is part of the address bar's row.
fn typed(cx: &mut TestAppContext) -> &'static str {
    match cx.read(|cx| AppState::get(cx).settings.show_address_bar) {
        true => "txt",
        false => "",
    }
}

/// Gives pane `id` things to lose: a folder to go back to, a filter and what
/// is selected.
fn fill_pane(cx: &mut TestAppContext, fx: &Fixture, id: PaneId) {
    for name in ["one.txt", "two.txt", "three.md"] {
        fs::write(fx.root.join("docs/inner").join(name), name).unwrap();
    }
    let inner = common::wire(&fx.root.join("docs/inner"));
    cx.dispatch_action(fx.handle, NavigateTo(inner));
    settle(cx, fx);
    let two = common::wire(&fx.root.join("docs/inner/two.txt"));
    let filter = typed(cx);
    if !filter.is_empty() {
        run(cx, fx, CommandId::FilterCurrentDir);
        cx.simulate_input(fx.handle, filter);
    }
    settle(cx, fx);
    let pane = fx.ws.read_with(cx, |ws, _| ws.pane(id).cloned().unwrap());
    pane.update(cx, |p, cx| {
        p.state.selection.select_paths([two]);
        cx.notify();
    });
    settle(cx, fx);
}

/// What [`fill_pane`] gave the pane `ws` has active.
fn assert_filled(cx: &mut TestAppContext, fx: &Fixture, ws: &Entity<WorkspaceView>, context: &str) {
    let at = |rel: &str| common::wire(&fx.root.join(rel));
    let filter = typed(cx);
    ws.read_with(cx, |ws, cx| {
        let state = &ws.active_pane().read(cx).state;
        assert_eq!(state.path(), at("docs/inner"), "{context}");
        assert_eq!(state.filter(), filter, "{context}: the filter");
        let bar = ws.filter_field(cx).unwrap_or_default();
        assert_eq!(bar, filter, "{context}: and its bar");
        let shown = if filter.is_empty() { 3 } else { 2 };
        assert_eq!(state.len(), shown, "{context}: it still filters");
        assert_eq!(
            state.selected_paths(),
            [at("docs/inner/two.txt")],
            "{context}: the selection"
        );
        assert!(state.can_go_back(), "{context}: the way back");
    });
}

/// Where the pointer stays with the window a drag began in (X11, Windows,
/// macOS), the window under it lights the same places as its own panes would,
/// and the pane lands there with all it had.
#[cfg(not(target_os = "macos"))]
#[gpui_kit::test]
fn a_pane_lands_beside_a_pane_of_another_window(cx: &mut TestAppContext) {
    for side in SIDES {
        let grip = match side {
            Side::Left | Side::Up => Grip::Title,
            _ => Grip::Bar,
        };
        let (fx, left, right) = two_panes(cx, FLOATING_ISLANDS_ID, grip);
        fill_pane(cx, &fx, right);
        let (other, ws) = window_beside(cx, &fx);
        let own = ws.read_with(cx, |ws, _| ws.workspace().active_pane());
        let there = only_pane(cx, other);
        let over = edge(there, side, 24.) + point(px(1400.), px(0.));
        let grip = grip_at(cx, &fx, right, grip);
        hold(cx, &fx, grip, over);
        common::settle(cx, other, 3);
        let shown = ws
            .read_with(cx, |ws, _| ws.new_pane_highlight())
            .unwrap_or_else(|| panic!("{side:?}: nothing lit in the other window"));
        assert_eq!(lit(cx, &fx), None, "{side:?}: nor in its own");
        assert_eq!(panes(cx, &fx), [left, right], "{side:?}: not before");

        release(cx, &fx, over);
        cx.run_until_parked();
        common::settle(cx, other, 3);
        assert_eq!(panes(cx, &fx), [left], "{side:?}: it left");
        let (tabs, now, active) = ws.read_with(cx, |ws, _| {
            let model = ws.workspace();
            (
                model.tabs().len(),
                model.active_tab().panes(),
                model.active_pane(),
            )
        });
        assert_eq!((tabs, now.len()), (1, 2), "{side:?}: in the split");
        let first = matches!(side, Side::Left | Side::Up);
        assert_eq!(now[usize::from(first)], own, "{side:?}");
        assert_eq!(now[usize::from(!first)], active, "{side:?}: focused");
        assert_filled(cx, &fx, &ws, &format!("{side:?}"));

        let slot = SharedString::from(format!("pane-slot-{active}"));
        let landed = cx
            .update_window(other, |_, w, cx| {
                w.render_frame(cx);
                w.try_find(slot).map(|e| e.bounds())
            })
            .unwrap();
        if let Some(landed) = landed {
            let off = (landed.center() - shown.center()).magnitude();
            assert!(off < 12., "{side:?}: lit {shown:?}, landed {landed:?}");
        }
        assert_eq!(cx.windows().len(), 2, "{side:?}: no window opened");
        for h in [fx.handle, other] {
            let _ = cx.update_window(h, |_, w, _| w.remove_window());
        }
        drop((fx, ws));
        cx.run_until_parked();
    }
}

/// What the other window lights ends with the pointer's visit, wherever its
/// own pointer was last, and with the drag, before it draws again.
#[cfg(not(target_os = "macos"))]
#[gpui_kit::test]
fn a_window_lights_only_while_the_pane_is_over_it(cx: &mut TestAppContext) {
    let (fx, left, right) = two_panes(cx, FLOATING_ISLANDS_ID, Grip::Title);
    let (other, ws) = window_beside(cx, &fx);
    let there = only_pane(cx, other);
    let its_own = MouseMoveEvent {
        position: edge(there, Side::Right, 20.),
        pressed_button: None,
        modifiers: Modifiers::default(),
    };
    cx.update_window(other, |_, w, cx| {
        w.dispatch_event(its_own.to_platform_input(), cx);
    })
    .unwrap();
    let highlight = |cx: &mut TestAppContext| ws.read_with(cx, |ws, _| ws.new_pane_highlight());
    let grip = grip_at(cx, &fx, right, Grip::Title);
    let over = edge(there, Side::Left, 24.) + point(px(1400.), px(0.));
    for back in [point(px(640.), px(500.)), point(px(600.), px(1500.))] {
        hold(cx, &fx, grip, over);
        assert!(highlight(cx).is_some());
        move_to(cx, &fx, over, back);
        assert_eq!(highlight(cx), None, "the pane went on to {back:?}");
        common::settle(cx, other, 3);
        assert_eq!(highlight(cx), None, "and it stays dark");
        cx.simulate_keystrokes(fx.handle, "escape");
        settle(cx, &fx);
        release(cx, &fx, back);
    }
    hold(cx, &fx, grip, over);
    cx.simulate_keystrokes(fx.handle, "escape");
    settle(cx, &fx);
    assert_eq!(highlight(cx), None, "given up");
    release(cx, &fx, over);
    cx.run_until_parked();
    assert_eq!(panes(cx, &fx), [left, right]);
}

/// Peeks go along with their listings, so that what is selected in them holds,
/// and so does the pane's own choice on Source Control.
#[cfg(not(target_os = "macos"))]
#[gpui_kit::test]
fn a_moved_pane_keeps_its_peeks_and_what_is_selected_in_them(cx: &mut TestAppContext) {
    let (fx, _, right) = two_panes(cx, DEFAULT_ID, Grip::Bar);
    fs::write(fx.root.join("docs/inner/one.txt"), "one").unwrap();
    let at = |rel: &str| common::wire(&fx.root.join(rel));
    cx.dispatch_action(fx.handle, NavigateTo(at("docs")));
    settle(cx, &fx);
    let pane = fx
        .ws
        .read_with(cx, |ws, _| ws.pane(right).cloned().unwrap());
    pane.update(cx, |p, cx| p.toggle_peek(&at("docs/inner"), cx));
    cx.run_until_parked();
    settle(cx, &fx);
    pane.update(cx, |p, cx| {
        p.state.selection.select_paths([at("docs/inner/one.txt")]);
        cx.notify();
    });
    let (other, ws) = window_beside(cx, &fx);
    let over = edge(only_pane(cx, other), Side::Left, 24.) + point(px(1400.), px(0.));
    let from = grip_at(cx, &fx, right, Grip::Bar);
    hold(cx, &fx, from, over);
    release(cx, &fx, over);
    cx.run_until_parked();
    common::settle(cx, other, 3);
    ws.read_with(cx, |ws, cx| {
        let state = &ws.active_pane().read(cx).state;
        assert_eq!(state.path(), at("docs"));
        assert!(state.peek.expanded.contains(&at("docs/inner")));
        assert_eq!(state.selected_paths(), [at("docs/inner/one.txt")]);
    });
}

/// What runs in a window's terminal is not ended by its pane going elsewhere.
#[cfg(unix)]
#[gpui_kit::test]
fn a_window_with_a_terminal_outlives_its_only_pane(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let pane = active(cx, &fx);
    fill_pane(cx, &fx, pane);
    run(cx, &fx, CommandId::ToggleTerminal);
    let (other, ws) = window_beside(cx, &fx);
    let target = ws.read_with(cx, |ws, _| ws.client_id());
    let moved = cx
        .update_window(fx.handle, |_, w, cx| {
            ui::transfer_tab(fx.ws.clone(), 0, target, None, w, cx)
        })
        .unwrap();
    assert!(moved);
    settle(cx, &fx);
    common::settle(cx, other, 3);
    assert_filled(cx, &fx, &ws, "the pane went");
    assert_eq!(cx.windows().len(), 2, "its window stayed");
    fx.ws.read_with(cx, |ws, cx| {
        assert!(ws.terminal_visible());
        assert_eq!(ws.workspace().tabs().len(), 1);
        let folder = ws.active_pane().read(cx).state.path().to_string();
        assert_eq!(folder, common::wire(&fx.root.join("docs/inner")));
    });
}

/// Where the platform carries the drag between windows (Wayland), the other
/// window hears the pointer itself.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn a_carried_pane_lands_beside_a_pane_of_another_window(cx: &mut TestAppContext) {
    let (fx, left, right) = two_panes(cx, FLOATING_ISLANDS_ID, Grip::Bar);
    fill_pane(cx, &fx, right);
    cx.set_start_external_drag_result(fx.handle, true);
    let (other, ws) = window_beside(cx, &fx);
    let there = only_pane(cx, other);
    let grip = grip_at(cx, &fx, right, Grip::Bar);
    // Out of its window at the bottom: where that is on the screen says
    // nothing about the other window.
    hold(cx, &fx, grip, point(px(600.), px(900.)));
    let highlight = |cx: &mut TestAppContext| ws.read_with(cx, |ws, _| ws.new_pane_highlight());
    assert_eq!(highlight(cx), None);

    let over = |cx: &mut TestAppContext, event| {
        let event = PlatformInput::FileDrop(event);
        cx.update_window(other, |_, w, cx| w.dispatch_event(event, cx))
            .unwrap();
        common::settle(cx, other, 3);
    };
    let paths = || gpui_kit::ExternalPaths(Default::default());
    let position = edge(there, Side::Right, 24.);
    over(
        cx,
        FileDropEvent::Entered {
            position,
            paths: paths(),
        },
    );
    over(cx, FileDropEvent::Pending { position });
    assert!(highlight(cx).is_some(), "it lights there");
    let landing = cx
        .update_window(other, |_, w, cx| {
            w.render_frame(cx);
            w.try_find("tab-landing").is_some()
        })
        .unwrap();
    assert!(!landing, "the strip does not say it becomes a tab as well");

    // It leaves again, and comes back.
    over(cx, FileDropEvent::Exited);
    assert_eq!(highlight(cx), None, "gone with the pointer");
    over(
        cx,
        FileDropEvent::Entered {
            position,
            paths: paths(),
        },
    );
    over(cx, FileDropEvent::Pending { position });
    over(cx, FileDropEvent::Submit { position });
    send(cx, &fx, PlatformInput::FileDrop(FileDropEvent::Ended));
    cx.run_until_parked();
    common::settle(cx, other, 3);

    assert_eq!(panes(cx, &fx), [left]);
    let shape = ws.read_with(cx, |ws, _| {
        let model = ws.workspace();
        (model.tabs().len(), model.active_tab().panes().len())
    });
    assert_eq!(shape, (1, 2));
    assert_filled(cx, &fx, &ws, "carried");
    assert_eq!(cx.windows().len(), 2, "no window opened");
}

/// A window's only pane, with titles on and no tab bar, moves too, by its
/// title or its address bar, and takes its window with it.
#[cfg(not(target_os = "macos"))]
#[gpui_kit::test]
fn the_only_pane_moves_to_another_window_by_its_title(cx: &mut TestAppContext) {
    the_only_pane_moves(cx, Grip::Title);
}

#[cfg(not(target_os = "macos"))]
#[gpui_kit::test]
fn the_only_pane_moves_to_another_window_by_its_bar(cx: &mut TestAppContext) {
    the_only_pane_moves(cx, Grip::Bar);
}

#[cfg(not(target_os = "macos"))]
fn the_only_pane_moves(cx: &mut TestAppContext, grip: Grip) {
    let fx = fixture_with(cx, |s| {
        s.layout_theme = FLOATING_ISLANDS_ID.into();
        s.show_window_controls = false;
        s.show_address_bar = grip == Grip::Bar;
        s.show_folder_title = true;
    });
    assert_eq!(find(cx, &fx, ("tab", 0usize)), None, "no tab bar");
    let pane = active(cx, &fx);
    fill_pane(cx, &fx, pane);
    let (other, ws) = window_beside(cx, &fx);
    let there = only_pane(cx, other);
    let from = match grip {
        Grip::Bar => {
            let bar = find(cx, &fx, "breadcrumbs").expect("a bar");
            point(bar.right() - px(16.), bar.center().y)
        }
        _ => grip_at(cx, &fx, pane, grip),
    };

    // On nothing of its own, on the desktop, or given up: it stays.
    let home = point(px(640.), px(500.));
    hold(cx, &fx, from, home);
    assert_eq!(lit(cx, &fx), None, "{grip:?}: no place in its own window");
    release(cx, &fx, home);
    let desktop = point(px(600.), px(1500.));
    hold(cx, &fx, from, desktop);
    release(cx, &fx, desktop);
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 2, "{grip:?}: it has its own window");
    let over = edge(there, Side::Left, 24.) + point(px(1400.), px(0.));
    hold(cx, &fx, from, over);
    cx.simulate_keystrokes(fx.handle, "escape");
    settle(cx, &fx);
    common::settle(cx, other, 3);
    let highlight = ws.read_with(cx, |ws, _| ws.new_pane_highlight());
    assert_eq!(highlight, None, "{grip:?}: Escape puts the light out");
    release(cx, &fx, over);
    cx.run_until_parked();
    assert_eq!(panes(cx, &fx), [pane], "{grip:?}: given up, it stays");
    assert_filled(cx, &fx, &fx.ws, "given up");
    let count = ws.read_with(cx, |ws, _| ws.workspace().active_tab().panes().len());
    assert_eq!(count, 1, "{grip:?}");

    hold(cx, &fx, from, over);
    let e = MouseUpEvent {
        button: MouseButton::Left,
        position: over,
        modifiers: Modifiers::default(),
        click_count: 1,
    };
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(e.to_platform_input(), cx);
    })
    .unwrap();
    cx.run_until_parked();
    common::settle(cx, other, 3);
    assert_eq!(cx.windows(), [other], "{grip:?}: its window closed");
    assert_filled(cx, &fx, &ws, "the only pane");
    let count = ws.read_with(cx, |ws, _| ws.workspace().active_tab().panes().len());
    assert_eq!(count, 2, "{grip:?}: beside the other's");
}

/// A file picker's pane goes nowhere, and no pane goes into a picker.
#[gpui_kit::test]
fn a_pickers_pane_is_not_dragged(cx: &mut TestAppContext) {
    let first = fixture(cx);
    let request = PickerRequest::default();
    let (_answer, handle) = cx
        .update(|cx| ui::open_file_picker(request, None, cx))
        .expect("a picker");
    let ws = cx.update(|cx| ui::workspace_of(handle, cx)).unwrap();
    let fx = Fixture {
        handle,
        ws,
        ..first
    };
    settle(cx, &fx);
    let bar = find(cx, &fx, "breadcrumbs").expect("its bar");
    let from = point(bar.right() - px(16.), bar.center().y);
    hold(cx, &fx, from, from + point(px(0.), px(200.)));
    assert!(cx.update(|cx| !cx.has_active_drag()));
}

/// Carries the drag from `from` to `to`, then holds the link modifier without
/// moving and lets go: what was lit before and while it was held.
#[cfg(unix)]
fn drop_a_link(
    cx: &mut TestAppContext,
    fx: &Fixture,
    from: Point<Pixels>,
    to: Point<Pixels>,
) -> [Option<Bounds<Pixels>>; 2] {
    let modifiers = Modifiers {
        alt: true,
        platform: cfg!(target_os = "macos"),
        ..Modifiers::default()
    };
    hold(cx, fx, from, to);
    let before = lit(cx, fx);
    let held = gpui_kit::ModifiersChangedEvent {
        modifiers,
        capslock: Default::default(),
    };
    send(cx, fx, PlatformInput::ModifiersChanged(held));
    let during = lit(cx, fx);
    let up = MouseUpEvent {
        button: MouseButton::Left,
        position: to,
        modifiers,
        click_count: 1,
    };
    send(cx, fx, up.to_platform_input());
    cx.run_until_parked();
    settle(cx, fx);
    [before, during]
}

#[cfg(unix)]
fn assert_only_new(fx: &Fixture, before: &[String], link: &str, target: &str, case: &str) {
    let (link, target) = (fx.root.join(link), fx.root.join(target));
    assert_eq!(fs::read_link(&link).ok(), Some(target), "{case}");
    fs::remove_file(link).unwrap();
    assert_eq!(disk(fx), before, "{case}: nothing else changed");
}

/// #2505: with Alt held (Command and Option on macOS), a sidebar place, a tab
/// or a pane let go over a pane leaves a link to its folder there, wherever on
/// the pane it is, and the whole pane lights.
#[cfg(unix)]
#[gpui_kit::test]
fn alt_links_a_place_a_tab_or_a_pane_into_the_pane_under_it(cx: &mut TestAppContext) {
    let (fx, left, right) = two_panes(cx, FLOATING_ISLANDS_ID, Grip::Title);
    let before = disk(&fx);
    let onto = whole_box(cx, &fx, left);
    let near_edge = point(onto.left() + px(30.), onto.center().y);

    let from = bookmark(cx, &fx);
    let [split, linked] = drop_a_link(cx, &fx, from, near_edge);
    assert!(split.is_some_and(|s| s != onto), "it would split it");
    assert_eq!(linked, Some(onto), "the whole pane");
    assert_only_new(&fx, &before, "work/proj/docs - Link", "docs", "a bookmark");

    let from = grip_at(cx, &fx, right, Grip::Title);
    let [_, linked] = drop_a_link(cx, &fx, from, near_edge);
    assert_eq!(linked, Some(onto));
    assert_only_new(&fx, &before, "work/proj/docs - Link", "docs", "a pane");
    assert_eq!(panes(cx, &fx), [left, right], "no pane moved");

    open_tab(cx, &fx, "work/other");
    show_tab(cx, &fx, 0);
    let from = find(cx, &fx, ("tab", 1usize)).unwrap().center();
    let [_, linked] = drop_a_link(cx, &fx, from, near_edge);
    assert_eq!(linked, Some(onto));
    let link = "work/proj/other - Link";
    assert_only_new(&fx, &before, link, "work/other", "a tab");
    assert_eq!(tab_count(cx, &fx), 2, "the tab stays");
    assert_eq!(cx.windows().len(), 1);

    // On the folder it shows itself there is nothing to link.
    open_tab(cx, &fx, "work/proj");
    show_tab(cx, &fx, 0);
    let from = find(cx, &fx, ("tab", 1usize)).unwrap().center();
    let [_, linked] = drop_a_link(cx, &fx, from, near_edge);
    assert_eq!(linked, None);
    assert_eq!(disk(&fx), before);
    assert_eq!(tab_count(cx, &fx), 3, "it stays a tab");
    assert_eq!(cx.windows().len(), 1, "and gets no window");
}

/// #2505: a folder dragged from a listing is linked to, not moved, and a
/// pane's edge does not open it; none is linked to inside itself.
#[cfg(unix)]
#[gpui_kit::test]
fn alt_links_a_dragged_folder_and_never_into_itself(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::MillerLayers1);
    let before = disk(&fx);
    let area = pane_column(cx, &fx);
    let crumb = cx.update_window(fx.handle, |_, w, _| {
        let window = Bounds::new(Point::default(), w.viewport_size());
        crumbs(w, window).last().expect("a crumb").center()
    });
    let crumb = crumb.unwrap();
    for to in [area.center(), edge(area, Side::Right, 24.), crumb] {
        let from = miller_entry(cx, &fx, "work/assets").center();
        let [_, linked] = drop_a_link(cx, &fx, from, to);
        assert_eq!(linked, None, "no new pane");
        let link = "work/proj/assets - Link";
        assert_only_new(&fx, &before, link, "work/assets", "a folder");
    }
    let from = miller_entry(cx, &fx, "work/proj").center();
    drop_a_link(cx, &fx, from, area.center());
    assert_eq!(disk(&fx), before, "the listed folder has no link to itself");
    assert_eq!(panes(cx, &fx).len(), 1);

    let notes = common::wire(&fx.root.join("work/proj/notes.txt"));
    let row = named(cx, &fx, format!("entry-{notes}"));
    let from = point(row.left() + px(120.), row.center().y);
    let below = edge(pane_column(cx, &fx), Side::Down, 24.);
    drop_a_link(cx, &fx, from, below);
    assert_eq!(disk(&fx), before, "nor a link to what it lists already");

    let docs = common::wire(&fx.root.join("docs"));
    cx.dispatch_action(fx.handle, NavigateTo(docs));
    settle(cx, &fx);
    let from = bookmark(cx, &fx);
    let area = pane_column(cx, &fx);
    let [split, linked] = drop_a_link(cx, &fx, from, edge(area, Side::Right, 24.));
    assert!(split.is_some());
    assert_eq!(linked, None);
    assert_eq!(disk(&fx), before);
}

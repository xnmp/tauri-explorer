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
    // The window has the user's focus: a press elsewhere blurs (and so
    // commits) an open rename box only in an active window.
    cx.update_window(handle, |_, w, _| w.activate_window())
        .unwrap();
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
        keys(cx, &fx, "ctrl-a");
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
        keys(cx, &fx, "ctrl-a");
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
        keys(cx, &fx, "ctrl-a");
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

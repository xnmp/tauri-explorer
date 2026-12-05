//! Headless UI tests for Folder Peek (#1238, #1240, #1241): real temp dirs,
//! real views, simulated input. Each test asserts what the user sees: the
//! rows listed, the selection, where things are drawn.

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
use explorer_gpui::ui::pane::{PaneEvent, ToastKind};
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Pixels, Point,
    SharedString, TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

fn s(p: &Path) -> String {
    explorer_gpui::domain::wire::to_wire(p)
}

/// root/{alpha/{inner/{deep.txt}, one.txt, two.txt}, beta/, big/{f00..f09},
/// notes.txt, zeta.md}
fn fixture(cx: &mut TestAppContext) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::create_dir_all(root.join("alpha/inner")).unwrap();
    fs::write(root.join("alpha/inner/deep.txt"), "").unwrap();
    fs::write(root.join("alpha/one.txt"), "1").unwrap();
    fs::write(root.join("alpha/two.txt"), "2").unwrap();
    fs::create_dir(root.join("beta")).unwrap();
    fs::create_dir(root.join("big")).unwrap();
    for i in 0..10 {
        fs::write(root.join(format!("big/f{i:02}.txt")), "").unwrap();
    }
    fs::write(root.join("notes.txt"), "notes").unwrap();
    fs::write(root.join("zeta.md"), "# zeta").unwrap();
    let start = s(&root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path| Ok(()));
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
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
            .unwrap();
    }
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run(id));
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

fn click(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    settle(cx, fx);
}

fn pane<R>(cx: &mut TestAppContext, fx: &Fixture, f: impl FnOnce(&PaneState) -> R) -> R {
    fx.ws
        .read_with(cx, |ws, cx| f(&ws.active_pane().read(cx).state))
}

/// The listed rows as paths relative to the root.
fn rows(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let root = format!("{}/", s(&fx.root));
    pane(cx, fx, |st| {
        (0..st.len())
            .map(|i| st.path_at(i).trim_start_matches(&root).to_string())
            .collect()
    })
}

fn selected(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let root = format!("{}/", s(&fx.root));
    let mut out: Vec<String> = pane(cx, fx, |st| {
        st.selected_entries()
            .into_iter()
            .map(|(p, _)| p.trim_start_matches(&root).to_string())
            .collect()
    });
    out.sort();
    out
}

fn cursor(cx: &mut TestAppContext, fx: &Fixture) -> Option<String> {
    let root = format!("{}/", s(&fx.root));
    pane(cx, fx, |st| {
        st.cursor()
            .map(|c| st.path_at(c).trim_start_matches(&root).to_string())
    })
}

fn id(prefix: &str, p: &Path) -> SharedString {
    SharedString::from(format!("{prefix}-{}", s(p)))
}

fn find(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> Option<Bounds<Pixels>> {
    let id = id.into();
    cx.update_window(fx.handle, move |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

fn bounds(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> Bounds<Pixels> {
    let id = id.into();
    let shown = id.clone();
    find(cx, fx, id).unwrap_or_else(|| panic!("{shown:?} is drawn"))
}

fn texts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

fn near(a: Pixels, b: Pixels, tolerance: f32) -> bool {
    (f32::from(a) - f32::from(b)).abs() <= tolerance
}

type Toasts = Rc<std::cell::RefCell<Vec<(ToastKind, String)>>>;

fn record_toasts(cx: &mut TestAppContext, fx: &Fixture) -> Toasts {
    let toasts: Toasts = Rc::default();
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let sink = toasts.clone();
    cx.update(|cx| {
        cx.subscribe(&pane, move |_, ev: &PaneEvent, _| {
            if let PaneEvent::Toast(kind, msg) = ev {
                sink.borrow_mut().push((*kind, msg.clone()));
            }
        })
        .detach()
    });
    toasts
}

// ── Details ────────────────────────────────────────────────────────────────

#[gpui_kit::test]
fn a_caret_opens_a_folder_in_place_indented_under_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let alpha = fx.root.join("alpha");
    click(cx, &fx, id("caret", &alpha));
    assert_eq!(
        rows(cx, &fx),
        [
            "alpha",
            "alpha/inner",
            "alpha/one.txt",
            "alpha/two.txt",
            "beta",
            "big",
            "notes.txt",
            "zeta.md"
        ]
    );
    // Children sit under their folder: their caret one 22px level right,
    // their row spanning the same width as a top-level row.
    let top = bounds(cx, &fx, id("caret", &alpha));
    let child = bounds(cx, &fx, id("caret", &alpha.join("inner")));
    assert!(
        near(child.left() - top.left(), px(22.), 0.5),
        "{top:?} {child:?}"
    );
    let row = bounds(cx, &fx, id("entry", &fx.root.join("notes.txt")));
    let nested = bounds(cx, &fx, id("entry", &alpha.join("one.txt")));
    assert!(near(row.left(), nested.left(), 0.5) && near(row.right(), nested.right(), 0.5));
    // The open folder's row stays where it was; the listing did not navigate.
    assert_eq!(pane(cx, &fx, |st| st.path().to_string()), s(&fx.root));
}

#[gpui_kit::test]
fn nested_peeks_are_remembered_and_empty_folders_say_so(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let alpha = fx.root.join("alpha");
    click(cx, &fx, id("caret", &alpha));
    click(cx, &fx, id("caret", &alpha.join("inner")));
    click(cx, &fx, id("caret", &fx.root.join("beta")));
    let shown = rows(cx, &fx);
    assert!(
        shown.contains(&"alpha/inner/deep.txt".to_string()),
        "{shown:?}"
    );
    assert!(texts(cx, &fx).contains(&"Empty folder".to_string()));
    // Closing the outer folder hides everything under it; reopening it
    // brings back the nested peek.
    click(cx, &fx, id("caret", &alpha));
    assert!(!rows(cx, &fx).iter().any(|r| r.starts_with("alpha/")));
    click(cx, &fx, id("caret", &alpha));
    assert!(rows(cx, &fx).contains(&"alpha/inner/deep.txt".to_string()));
}

#[gpui_kit::test]
fn escape_clears_the_selection_then_closes_the_peek_holding_the_cursor(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let alpha = fx.root.join("alpha");
    click(cx, &fx, id("caret", &alpha));
    click(cx, &fx, id("entry", &alpha.join("one.txt")));
    assert_eq!(selected(cx, &fx), ["alpha/one.txt"]);
    keys(cx, &fx, "escape");
    assert!(selected(cx, &fx).is_empty());
    assert!(
        rows(cx, &fx).contains(&"alpha/one.txt".to_string()),
        "first Escape keeps the peek"
    );
    keys(cx, &fx, "escape");
    assert!(
        !rows(cx, &fx).contains(&"alpha/one.txt".to_string()),
        "second Escape closes it"
    );
    assert_eq!(cursor(cx, &fx).as_deref(), Some("alpha"));
}

#[gpui_kit::test]
fn select_all_and_type_ahead_stay_at_the_top_level(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    click(cx, &fx, id("caret", &fx.root.join("alpha")));
    click(cx, &fx, id("entry", &fx.root.join("notes.txt")));
    keys(cx, &fx, "ctrl-a");
    assert_eq!(
        selected(cx, &fx),
        ["alpha", "beta", "big", "notes.txt", "zeta.md"]
    );
    // "o" would match alpha/one.txt first in row order; type-ahead skips it.
    keys(cx, &fx, "escape");
    keys(cx, &fx, "o");
    assert_ne!(cursor(cx, &fx).as_deref(), Some("alpha/one.txt"));
}

#[gpui_kit::test]
fn caretless_rows_toggle_on_click_and_refuse_double_click(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    settings(cx, &fx, |s| s.folder_peek_carets = false);
    let alpha = fx.root.join("alpha");
    assert!(find(cx, &fx, id("caret", &alpha)).is_none(), "no carets");
    click(cx, &fx, id("entry", &alpha));
    assert!(
        rows(cx, &fx).contains(&"alpha/one.txt".to_string()),
        "a click opens it"
    );
    assert_eq!(selected(cx, &fx), ["alpha"]);
    let toasts = record_toasts(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| {
        w.double_click(id("entry", &alpha), cx)
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(
        pane(cx, &fx, |st| st.path().to_string()),
        s(&fx.root),
        "no navigation"
    );
    let toasts = toasts.borrow();
    assert!(
        toasts
            .iter()
            .any(|(_, m)| m.starts_with("Double-click is disabled while peek carets are off")),
        "{toasts:?}"
    );
}

#[gpui_kit::test]
fn turning_folder_peek_off_restores_the_flat_listing(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    click(cx, &fx, id("caret", &fx.root.join("alpha")));
    run(cx, &fx, CommandId::ToggleFolderPeek);
    assert_eq!(
        rows(cx, &fx),
        ["alpha", "beta", "big", "notes.txt", "zeta.md"]
    );
    assert!(find(cx, &fx, id("caret", &fx.root.join("alpha"))).is_none());
    // Back on, the session's peeks return.
    run(cx, &fx, CommandId::ToggleFolderPeek);
    assert!(rows(cx, &fx).contains(&"alpha/one.txt".to_string()));
}

#[gpui_kit::test]
fn a_restored_tab_reopens_its_peeks_and_a_new_tab_has_none(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    click(cx, &fx, id("caret", &fx.root.join("alpha")));
    run(cx, &fx, CommandId::NewTab);
    assert!(
        !rows(cx, &fx).contains(&"alpha/one.txt".to_string()),
        "fresh tab"
    );
    click(cx, &fx, ("tab", 0usize));
    run(cx, &fx, CommandId::CloseTab);
    assert!(!rows(cx, &fx).contains(&"alpha/one.txt".to_string()));
    run(cx, &fx, CommandId::RestoreClosedTab);
    assert!(
        rows(cx, &fx).contains(&"alpha/one.txt".to_string()),
        "#1308"
    );
}

// ── List ───────────────────────────────────────────────────────────────────

#[gpui_kit::test]
fn list_cards_scroll_under_their_folder_and_more_spills_then_less_returns(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewList);
    let big = fx.root.join("big");
    click(cx, &fx, id("caret", &big));
    let header = bounds(cx, &fx, id("entry", &big));
    let card = bounds(cx, &fx, id("list-card", &big));
    // The card hangs under its header, as wide as the column, six rows tall.
    assert!(
        near(card.top(), header.bottom() + px(2.), 0.5),
        "{header:?} {card:?}"
    );
    assert!(near(card.size.width, px(260.), 0.5), "{card:?}");
    assert!(near(card.size.height, px(180.), 0.5), "{card:?}");
    let first = bounds(cx, &fx, id("entry", &big.join("f00.txt")));
    assert!(first.top() >= card.top() && first.bottom() <= card.bottom() + px(0.5));
    assert!(texts(cx, &fx).contains(&"+4 more".to_string()));
    // +N more spills the rows below the header; Less returns to the card.
    click(cx, &fx, id("list-more", &big));
    assert!(find(cx, &fx, id("list-card", &big)).is_none());
    let last = bounds(cx, &fx, id("entry", &big.join("f09.txt")));
    assert!(
        near(last.left(), header.left(), 0.5),
        "spilled rows share the header's column"
    );
    click(cx, &fx, id("list-less", &big));
    assert!(find(cx, &fx, id("list-card", &big)).is_some());
}

#[gpui_kit::test]
fn list_arrows_walk_into_a_card_and_stop_at_the_column_end(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewList);
    let alpha = fx.root.join("alpha");
    click(cx, &fx, id("caret", &alpha));
    click(cx, &fx, id("entry", &alpha));
    keys(cx, &fx, "down");
    assert_eq!(selected(cx, &fx), ["alpha/inner"]);
    keys(cx, &fx, "down down down");
    assert_eq!(selected(cx, &fx), ["beta"]);
}

#[gpui_kit::test]
fn folder_peek_off_lays_list_out_row_major(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    settings(cx, &fx, |s| s.folder_peek = false);
    run(cx, &fx, CommandId::ViewList);
    let alpha = bounds(cx, &fx, id("entry", &fx.root.join("alpha")));
    let beta = bounds(cx, &fx, id("entry", &fx.root.join("beta")));
    // Side by side in one row, not one under the other.
    assert!(near(alpha.top(), beta.top(), 0.5), "{alpha:?} {beta:?}");
    assert!(beta.left() > alpha.right());
    // A fixed column count applies.
    settings(cx, &fx, |s| s.list_view_columns = 1);
    let alpha = bounds(cx, &fx, id("entry", &fx.root.join("alpha")));
    let beta = bounds(cx, &fx, id("entry", &fx.root.join("beta")));
    assert!(beta.top() >= alpha.bottom(), "{alpha:?} {beta:?}");
    keys(cx, &fx, "down");
    keys(cx, &fx, "down");
    assert_eq!(selected(cx, &fx), ["beta"]);
}

// ── Tiles ──────────────────────────────────────────────────────────────────

#[gpui_kit::test]
fn tiles_show_an_open_folder_in_a_panel_below_its_tile(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewTiles);
    let alpha = fx.root.join("alpha");
    click(cx, &fx, id("entry", &alpha));
    run(cx, &fx, CommandId::PeekFolder);
    let tile = bounds(cx, &fx, id("entry", &alpha));
    let panel = bounds(cx, &fx, id("tile-panel", &alpha));
    assert!(panel.top() >= tile.bottom(), "{tile:?} {panel:?}");
    for child in ["inner", "one.txt", "two.txt"] {
        let b = bounds(cx, &fx, id("entry", &alpha.join(child)));
        assert!(
            b.left() >= panel.left() && b.right() <= panel.right() && b.top() >= panel.top(),
            "{child} inside the panel: {b:?} {panel:?}"
        );
    }
    // Down from the folder enters its panel.
    keys(cx, &fx, "down");
    let at = cursor(cx, &fx).unwrap();
    assert!(at.starts_with("alpha/"), "{at}");
    // Nested folders do not peek in Tiles.
    assert!(find(cx, &fx, id("caret", &alpha.join("inner"))).is_none());
}

#[gpui_kit::test]
fn a_split_pane_starts_without_peeks(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    click(cx, &fx, id("caret", &fx.root.join("alpha")));
    run(cx, &fx, CommandId::SplitRight);
    assert!(!rows(cx, &fx).contains(&"alpha/one.txt".to_string()));
}

#[gpui_kit::test]
fn a_tile_caret_opens_and_closes_its_panel(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewTiles);
    let alpha = fx.root.join("alpha");
    assert!(
        find(cx, &fx, id("caret", &fx.root.join("notes.txt"))).is_none(),
        "files have none"
    );
    click(cx, &fx, id("caret", &alpha));
    assert!(find(cx, &fx, id("tile-panel", &alpha)).is_some());
    click(cx, &fx, id("caret", &alpha));
    assert!(find(cx, &fx, id("tile-panel", &alpha)).is_none());
}

/// Any way the tree shrinks under the cursor (here the setting going off)
/// leaves it on the folder that held it, so arrows continue from there.
#[gpui_kit::test]
fn a_cursor_inside_a_vanishing_peek_moves_to_its_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let big = fx.root.join("big");
    click(cx, &fx, id("caret", &big));
    click(cx, &fx, id("entry", &big.join("f03.txt")));
    run(cx, &fx, CommandId::ToggleFolderPeek);
    assert_eq!(cursor(cx, &fx).as_deref(), Some("big"));
    keys(cx, &fx, "down");
    assert_eq!(selected(cx, &fx), ["notes.txt"]);
}

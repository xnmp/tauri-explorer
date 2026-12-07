//! Headless UI tests for Folder Peek (#1238, #1240, #1241): real temp dirs,
//! real views, simulated input. Each test asserts what the user sees: the
//! rows listed, the selection, where things are drawn.

mod common;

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
use gpui_kit::InputEvent as _;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString,
    TestAppContext, WindowBounds, WindowOptions,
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

/// Drops onto a folder follow the WebView's `dropIntoDirectory` (folder and
/// Miller-background kinds): an item dropped into the folder it already
/// lives in is copied beside itself with the copy modifier and left alone
/// without it; a folder dropped into itself or its own descendant is skipped
/// silently while the rest of the drop goes ahead.
#[gpui_kit::test]
fn drops_into_an_items_own_folder_or_below_itself_follow_the_webview(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let alpha = fx.root.join("alpha");
    click(cx, &fx, id("caret", &alpha));
    let toasts = record_toasts(cx, &fx);
    let copy_modifier = if cfg!(target_os = "macos") {
        gpui_kit::Modifiers::alt()
    } else {
        gpui_kit::Modifiers::control()
    };
    let one = id("entry", &alpha.join("one.txt"));
    let alpha_row = id("entry", &alpha);
    // A plain drop of a peeked file on its own folder changes nothing.
    cx.update_window(fx.handle, |_, w, cx| {
        w.drag_to(one.clone(), alpha_row.clone(), cx)
    })
    .unwrap();
    settle(cx, &fx);
    assert!(alpha.join("one.txt").is_file());
    assert!(!alpha.join("one - Copy.txt").exists());
    // With the copy modifier it is duplicated beside itself.
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_modifiers_change(copy_modifier);
    cx.update_window(fx.handle, |_, w, cx| {
        w.drag_to(one.clone(), alpha_row.clone(), cx)
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(
        fs::read_to_string(alpha.join("one - Copy.txt"))
            .ok()
            .as_deref(),
        Some("1"),
        "a copy-drop into the item's own folder duplicates it"
    );
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_modifiers_change(gpui_kit::Modifiers::none());
    // alpha and notes.txt dragged onto alpha/inner: alpha cannot go inside
    // itself and is skipped; notes.txt still moves.
    click(cx, &fx, id("entry", &alpha));
    cx.update_window(fx.handle, |_, w, cx| {
        w.click_with_modifiers(
            id("entry", &fx.root.join("notes.txt")),
            gpui_kit::Modifiers::control(),
            cx,
        )
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(selected(cx, &fx).len(), 2, "{:?}", selected(cx, &fx));
    let inner = id("entry", &alpha.join("inner"));
    let notes = id("entry", &fx.root.join("notes.txt"));
    cx.update_window(fx.handle, |_, w, cx| w.drag_to(notes, inner, cx))
        .unwrap();
    settle(cx, &fx);
    assert!(
        alpha.join("inner/notes.txt").is_file(),
        "the rest of the drop moves"
    );
    assert!(alpha.join("inner/deep.txt").is_file() && alpha.join("one.txt").is_file());
    assert!(!alpha.join("inner/alpha").exists());
    assert!(
        toasts.borrow().iter().all(|(k, _)| *k != ToastKind::Error),
        "skipped silently: {:?}",
        toasts.borrow()
    );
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

/// A card edge with rows scrolled past it fades out over 28px
/// (`.list-card-scroll`'s mask, `cardFades`); an edge at the content's end
/// does not.
#[gpui_kit::test]
fn list_card_edges_fade_only_where_rows_are_scrolled_past(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewList);
    let big = fx.root.join("big");
    click(cx, &fx, id("caret", &big));
    let card = bounds(cx, &fx, id("list-card", &big));
    let bottom = bounds(cx, &fx, id("list-card-fade-bottom", &big));
    assert!(
        near(bottom.bottom(), card.bottom(), 0.5),
        "{bottom:?} {card:?}"
    );
    assert!(near(bottom.size.height, px(28.), 0.5), "{bottom:?}");
    assert!(near(bottom.size.width, card.size.width, 0.5), "{bottom:?}");
    // It covers the last visible row's lower part.
    let sixth = bounds(cx, &fx, id("entry", &big.join("f05.txt")));
    assert!(
        bottom.top() < sixth.bottom() && bottom.top() >= sixth.top(),
        "{bottom:?} {sixth:?}"
    );
    assert!(find(cx, &fx, id("list-card-fade-top", &big)).is_none());
    // Walking to the last row scrolls the card to its end: the top fades,
    // the bottom does not.
    click(cx, &fx, id("entry", &big.join("f00.txt")));
    keys(cx, &fx, "down down down down down down down down down");
    assert_eq!(selected(cx, &fx), ["big/f09.txt"]);
    let top = bounds(cx, &fx, id("list-card-fade-top", &big));
    assert!(near(top.top(), card.top(), 0.5), "{top:?} {card:?}");
    assert!(find(cx, &fx, id("list-card-fade-bottom", &big)).is_none());
    // A card that fits has no fade.
    let alpha = fx.root.join("alpha");
    click(cx, &fx, id("caret", &alpha));
    assert!(find(cx, &fx, id("list-card", &alpha)).is_some());
    assert!(find(cx, &fx, id("list-card-fade-bottom", &alpha)).is_none());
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
    // The listing selected its first entry; Down moves to the next.
    assert_eq!(selected(cx, &fx), ["alpha"]);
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

/// The open folder's tile and its panel read as one tab-and-page contour
/// (#1241, spec §9.3): the outline runs from the tile's top edge down round
/// the panel, and goes with the panel.
#[gpui_kit::test]
fn an_open_tiles_folder_joins_its_panel_in_one_outline(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewTiles);
    let alpha = fx.root.join("alpha");
    click(cx, &fx, id("caret", &alpha));
    let tile = bounds(cx, &fx, id("entry", &alpha));
    let panel = bounds(cx, &fx, id("tile-panel", &alpha));
    let outline = bounds(cx, &fx, id("tile-outline", &alpha));
    let near = |a: Pixels, b: Pixels| (f32::from(a) - f32::from(b)).abs() <= 1.0;
    assert!(near(outline.top(), tile.top()), "{outline:?} {tile:?}");
    assert!(
        near(outline.bottom(), panel.bottom()),
        "{outline:?} {panel:?}"
    );
    assert!(
        near(outline.left(), panel.left()) && near(outline.right(), panel.right()),
        "{outline:?} {panel:?}"
    );
    // The tab is the tile's own column, inside the contour's span.
    let centre = tile.center().x;
    assert!(
        centre > outline.left() && centre < outline.right(),
        "{tile:?} {outline:?}"
    );
    click(cx, &fx, id("caret", &alpha));
    assert!(find(cx, &fx, id("tile-outline", &alpha)).is_none());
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

fn pointer(cx: &mut TestAppContext, fx: &Fixture, event: gpui_kit::PlatformInput) {
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(event, cx);
    })
    .unwrap();
    settle(cx, fx);
}

/// A left-button drag from `from` to `to` in six moves.
fn drag(cx: &mut TestAppContext, fx: &Fixture, from: Point<Pixels>, to: Point<Pixels>) {
    let held = |at: Point<Pixels>, pressed: bool| {
        MouseMoveEvent {
            position: at,
            pressed_button: pressed.then_some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }
        .to_platform_input()
    };
    pointer(cx, fx, held(from, false));
    pointer(
        cx,
        fx,
        MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    for step in 1..=6 {
        let f = step as f32 / 6.0;
        let at = point(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f);
        pointer(cx, fx, held(at, true));
    }
    pointer(
        cx,
        fx,
        MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            modifiers: Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input(),
    );
}

/// `TilePanelGrip.svelte` (#1241, spec §9.2): an open Tiles panel has a
/// 52x14 grip straddling its far edge, with a 38x4 pill. The parity
/// report found GPUI's panel with none. Dragging it down grows the panel
/// by as much (to whole pixels), and up shrinks it, never below one row.
#[gpui_kit::test]
fn a_tile_panels_grip_sits_on_its_far_edge_and_drags_its_height(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewTiles);
    let big = fx.root.join("big");
    click(cx, &fx, id("caret", &big));
    let panel = bounds(cx, &fx, id("tile-panel", &big));
    let grip = bounds(cx, &fx, id("tile-panel-grip", &big));
    let pill = bounds(cx, &fx, id("tile-panel-grip-pill", &big));
    let before = selected(cx, &fx);
    assert!(near(grip.size.width, px(52.), 0.5) && near(grip.size.height, px(14.), 0.5));
    assert!(near(pill.size.width, px(38.), 0.5) && near(pill.size.height, px(4.), 0.5));
    assert!(
        near(grip.center().y, panel.bottom(), 0.5) && near(grip.center().x, panel.center().x, 0.5),
        "the grip straddles the panel's bottom edge: {grip:?} on {panel:?}"
    );
    let start = grip.center();
    drag(cx, &fx, start, point(start.x, start.y - px(30.)));
    let shorter = bounds(cx, &fx, id("tile-panel", &big));
    assert!(
        near(shorter.size.height, panel.size.height - px(30.), 1.0),
        "dragged up 30px: {panel:?} -> {shorter:?}"
    );
    let grip = bounds(cx, &fx, id("tile-panel-grip", &big));
    assert!(
        near(grip.center().y, shorter.bottom(), 0.5),
        "the grip follows"
    );
    // Far up: one tile row and the panel padding is the least it keeps.
    let start = grip.center();
    drag(cx, &fx, start, point(start.x, start.y - px(400.)));
    let least = bounds(cx, &fx, id("tile-panel", &big));
    assert!(
        least.size.height > px(60.) && least.size.height < shorter.size.height,
        "clamped at one row: {least:?}"
    );
    // A press on the grip is not a tile press: the selection stays.
    assert_eq!(selected(cx, &fx), before);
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

/// Manually hidden names stay out of peeked levels too, and show (ghosted)
/// with Show Manually Hidden on, as the pane's own listing does
/// (`visibleEntriesFor`, A:049).
#[gpui_kit::test]
fn manually_hidden_entries_stay_out_of_peeked_levels(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    cx.update(|cx| {
        let mut hidden = explorer_gpui::domain::manual_hidden::ManualHidden::default();
        hidden.hide(&s(&alpha), ["one.txt"]);
        cx.global_mut::<AppState>().manual_hidden = Arc::new(hidden);
        cx.refresh_windows();
    });
    run(cx, &fx, CommandId::ViewDetails);
    click(cx, &fx, id("caret", &alpha));
    assert_eq!(
        rows(cx, &fx),
        [
            "alpha",
            "alpha/inner",
            "alpha/two.txt",
            "beta",
            "big",
            "notes.txt",
            "zeta.md"
        ]
    );
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_manually_hidden = true));
    settle(cx, &fx);
    assert!(rows(cx, &fx).contains(&"alpha/one.txt".to_string()));
    // A filter's projection of the level keeps the rule too.
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_manually_hidden = false));
    settle(cx, &fx);
    keys(cx, &fx, "ctrl-f");
    cx.simulate_input(fx.handle, ".txt");
    settle(cx, &fx);
    assert!(
        !rows(cx, &fx).contains(&"alpha/one.txt".to_string()),
        "{:?}",
        rows(cx, &fx)
    );
}

/// The filter's kept folders come from what the pane shows: a folder whose
/// only match below it is manually hidden is not kept, so the filter does
/// not reveal the hidden entry (`peek-filter.svelte.ts`, `visibleEntriesFor`).
#[gpui_kit::test]
fn the_filter_keeps_no_folder_for_a_manually_hidden_match(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| {
        let mut hidden = explorer_gpui::domain::manual_hidden::ManualHidden::default();
        hidden.hide(&s(&fx.root.join("alpha/inner")), ["deep.txt"]);
        cx.global_mut::<AppState>().manual_hidden = Arc::new(hidden);
        cx.refresh_windows();
    });
    run(cx, &fx, CommandId::ViewDetails);
    keys(cx, &fx, "ctrl-f");
    cx.simulate_input(fx.handle, "deep");
    settle(cx, &fx);
    assert!(
        !rows(cx, &fx).contains(&"alpha".to_string()),
        "{:?}",
        rows(cx, &fx)
    );
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_manually_hidden = true));
    settle(cx, &fx);
    assert!(
        rows(cx, &fx).contains(&"alpha".to_string()),
        "{:?}",
        rows(cx, &fx)
    );
}

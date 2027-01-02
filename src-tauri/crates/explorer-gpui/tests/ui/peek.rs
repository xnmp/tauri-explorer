//! Headless UI tests for Folder Peek (#1238, #1240, #1241): real temp dirs,
//! real views, simulated input. Each test asserts what the user sees: the
//! rows listed, the selection, where things are drawn.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::layout::LayoutCatalog;
use explorer_gpui::model::pane::PaneState;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::a11y_probe;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::pane::{PaneEvent, ToastKind};
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::InputEvent as _;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, SharedString,
    TestAppContext, WindowBounds, WindowOptions,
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
    common::wire(p)
}

/// root/{alpha/{inner/{deep.txt}, one.txt, two.txt}, beta/, big/{f00..f09},
/// notes.txt, zeta.md}
fn fixture(cx: &mut TestAppContext) -> Fixture {
    fixture_with(cx, |_| {})
}

/// [`fixture`] plus whatever `extra` adds under the root before the window
/// opens.
fn fixture_with(cx: &mut TestAppContext, extra: impl FnOnce(&Path)) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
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
    extra(&root);
    let start = s(&root);
    let watcher = ManualWatcher::default();
    let shared = watcher.clone();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.settings.new_tab_home = false;
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(shared);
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
        watcher,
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
    cx.dispatch_action(fx.handle, Run::keys(id));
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
    let root = s(&fx.root);
    pane(cx, fx, |st| {
        (0..st.len())
            .map(|i| common::rel_to(&root, &st.path_at(i)))
            .collect()
    })
}

fn selected(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let root = s(&fx.root);
    let mut out: Vec<String> = pane(cx, fx, |st| {
        st.selected_entries()
            .into_iter()
            .map(|(p, _)| common::rel_to(&root, &p))
            .collect()
    });
    out.sort();
    out
}

fn cursor(cx: &mut TestAppContext, fx: &Fixture) -> Option<String> {
    let root = s(&fx.root);
    pane(cx, fx, |st| {
        st.cursor().map(|c| common::rel_to(&root, &st.path_at(c)))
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

/// `7aec0e7fe` (#1311, `e2e/folder-peek-list.spec.ts` "unboxed"): an open
/// List card is a group of rows with their guide lines and nothing else:
/// no tinted panel or hairline box around it, and no accent border. No
/// painted quad that is visible (a fill or a border) lies within 12px of
/// the card's own box on every side, for a card that fits and one that
/// scrolls, selected or not; the card's rows do draw.
#[gpui_kit::test]
fn list_cards_draw_no_box_around_their_rows(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewList);
    let (alpha, big) = (fx.root.join("alpha"), fx.root.join("big"));
    click(cx, &fx, id("caret", &alpha));
    click(cx, &fx, id("caret", &big));
    // A selected folder is the state in which a box would have been tinted
    // or accented.
    click(cx, &fx, id("entry", &big));
    for folder in [&alpha, &big] {
        let card = bounds(cx, &fx, id("list-card", folder));
        let (quads, scale) = cx
            .update_window(fx.handle, |_, w, _| (w.painted_quads(), w.scale_factor()))
            .unwrap();
        let edge = |q: &gpui_kit::Quad| {
            let b = q.bounds;
            [
                b.origin.x.0 / scale,
                b.origin.y.0 / scale,
                (b.origin.x.0 + b.size.width.0) / scale,
                (b.origin.y.0 + b.size.height.0) / scale,
            ]
        };
        let want = [
            f32::from(card.left()),
            f32::from(card.top()),
            f32::from(card.right()),
            f32::from(card.bottom()),
        ];
        let boxes = quads
            .iter()
            .filter(|q| {
                let borders = &q.border_widths;
                let bordered = !q.border_color.is_transparent()
                    && [borders.left, borders.top, borders.right, borders.bottom]
                        .iter()
                        .any(|w| w.0 > 0.0);
                (bordered || !q.background.is_transparent())
                    && edge(q)
                        .iter()
                        .zip(want)
                        .all(|(have, want)| (have - want).abs() <= 12.0)
            })
            .map(edge)
            .collect::<Vec<_>>();
        assert!(
            boxes.is_empty(),
            "{}: a box is painted around the card {want:?}: {boxes:?}",
            s(folder)
        );
    }
    let first = bounds(cx, &fx, id("entry", &alpha.join("one.txt")));
    assert!(first.size.height > px(0.), "the card's rows are drawn");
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

/// PS-23, `.list-card-scroll { overflow-y: scroll }`: a card always keeps
/// the 8px bar gutter (a card that fits too, #1920), draws the thin bar in
/// it while its rows overflow, and dragging the bar's thumb scrolls the
/// rows.
#[gpui_kit::test]
fn a_list_card_keeps_a_bar_gutter_and_its_thumb_scrolls_the_rows(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewList);
    let (big, alpha) = (fx.root.join("big"), fx.root.join("alpha"));
    click(cx, &fx, id("caret", &big));
    click(cx, &fx, id("caret", &alpha));
    for folder in [&big, &alpha] {
        let card = bounds(cx, &fx, id("list-card", folder));
        let rows: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .filter_map(|e| find(cx, &fx, id("entry", &e.unwrap().path())))
            .collect();
        assert!(!rows.is_empty());
        for row in rows {
            assert!(
                row.right() <= card.right() - px(8.) + px(0.5),
                "{}: a row reaches into the gutter: {row:?} {card:?}",
                s(folder)
            );
        }
    }
    let card = bounds(cx, &fx, id("list-card", &big));
    assert!(find(cx, &fx, id("card-vbar", &big)).is_some());
    let last = id("entry", &big.join("f09.txt"));
    assert!(
        find(cx, &fx, last.clone()).is_none_or(|b| b.bottom() > card.bottom()),
        "the last row starts below the card"
    );
    let x = card.right() - px(4.);
    drag(
        cx,
        &fx,
        point(x, card.top() + px(10.)),
        point(x, card.bottom() + px(100.)),
    );
    let at_end = bounds(cx, &fx, last);
    assert!(
        at_end.bottom() <= card.bottom() + px(0.5),
        "dragging the thumb to the end shows the last row: {at_end:?} {card:?}"
    );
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

/// `folder-peek-list.spec.ts` "assistive technology reads the List as a
/// tree": rows are tree items that say whether their folder is open, and an
/// open card is a group named for its folder. (Levels and sibling positions
/// are written too; the test snapshot cannot read them, so
/// `domain::folder_peek` tests the positions.)
#[gpui_kit::test]
fn the_list_reads_as_a_tree_with_open_cards_as_groups(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewList);
    let alpha = fx.root.join("alpha");
    click(cx, &fx, id("caret", &alpha));
    click(cx, &fx, id("entry", &alpha.join("one.txt")));
    let facts = |cx: &mut TestAppContext, el: SharedString| {
        cx.update_window(fx.handle, move |_, w, _| {
            let e = w
                .try_find(el.clone())
                .unwrap_or_else(|| panic!("{el} is drawn"));
            (
                e.role(),
                e.expanded(),
                e.selected(),
                e.label().map(str::to_string),
            )
        })
        .unwrap()
    };
    let flow = cx
        .update_window(fx.handle, |_, w, _| {
            w.try_find("list-flow").and_then(|e| e.role())
        })
        .unwrap();
    assert_eq!(flow, Some(Role::Tree));
    assert_eq!(
        facts(cx, id("entry", &alpha)),
        (
            Some(Role::TreeItem),
            Some(true),
            Some(false),
            Some("alpha".into())
        )
    );
    assert_eq!(
        facts(cx, id("entry", &fx.root.join("beta"))),
        (
            Some(Role::TreeItem),
            Some(false),
            Some(false),
            Some("beta".into())
        )
    );
    // A file is never expandable; the selected one says so.
    assert_eq!(
        facts(cx, id("entry", &alpha.join("one.txt"))),
        (
            Some(Role::TreeItem),
            None,
            Some(true),
            Some("one.txt".into())
        )
    );
    let card = facts(cx, id("list-card", &alpha));
    assert_eq!(
        (card.0, card.3),
        (Some(Role::Group), Some("alpha contents".into()))
    );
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

/// Records what assistive technology reads from the probed elements
/// (`ui::a11y_probe`) in a fresh frame.
fn record_a11y(cx: &mut TestAppContext, fx: &Fixture) {
    a11y_probe::record();
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
}

fn a11y(id: impl AsRef<str>) -> a11y_probe::Facts {
    let id = id.as_ref();
    a11y_probe::facts(id).unwrap_or_else(|| panic!("{id} is drawn and probed"))
}

/// The root's entries in listing order.
const TOP: [&str; 5] = ["alpha", "beta", "big", "notes.txt", "zeta.md"];

#[gpui_kit::test]
fn classic_list_reads_as_a_grid_of_cells_not_tree_items(cx: &mut TestAppContext) {
    // `ListView.svelte`: with Folder Peek off the List is a grid of rows of
    // cells, each with its column; a tree item there would have no tree.
    let fx = fixture(cx);
    settings(cx, &fx, |s| s.folder_peek = false);
    run(cx, &fx, CommandId::ViewList);
    record_a11y(cx, &fx);
    let grid = a11y("list-grid");
    let columns = grid.column_count.expect("the grid's column count");
    let rows = TOP.len().div_ceil(columns);
    assert_eq!(
        (grid.role, grid.label.as_deref(), grid.row_count),
        (Some(Role::Grid), Some("Files"), Some(rows))
    );
    for r in 0..rows {
        let row = a11y(format!("list-row-{r}"));
        assert_eq!(
            (row.role, row.row_index, row.parent.as_deref()),
            (Some(Role::Row), Some(r + 1), Some("list-grid")),
            "row {r}"
        );
    }
    for (pos, name) in TOP.iter().enumerate() {
        let cell = a11y(id("entry", &fx.root.join(name)));
        let row = format!("list-row-{}", pos / columns);
        assert_eq!(
            cell,
            a11y_probe::Facts {
                role: Some(Role::GridCell),
                label: Some(name.to_string()),
                column_index: Some(pos % columns + 1),
                selected: Some(pos == 0),
                parent: Some(row),
                ..Default::default()
            },
            "{name}"
        );
    }
    assert!(a11y_probe::with_role(Role::TreeItem).is_empty());
}

#[gpui_kit::test]
fn peek_list_rows_carry_sibling_positions_with_or_without_open_peeks(cx: &mut TestAppContext) {
    // `peekTreePositionLookup`: with nothing open a row's position is its
    // index + 1 among all entries (`list-column-flow.spec.ts`); inside a
    // peek it counts that folder's children.
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewList);
    record_a11y(cx, &fx);
    assert_eq!(a11y("list-flow").role, Some(Role::Tree));
    for (pos, name) in TOP.iter().enumerate() {
        let item = a11y(id("entry", &fx.root.join(name)));
        assert_eq!(
            (
                item.role,
                item.level,
                item.position_in_set,
                item.size_of_set,
                item.expanded
            ),
            (
                Some(Role::TreeItem),
                Some(1),
                Some(pos + 1),
                Some(TOP.len()),
                (pos < 3).then_some(false)
            ),
            "{name}"
        );
    }
    let alpha = fx.root.join("alpha");
    click(cx, &fx, id("caret", &alpha));
    record_a11y(cx, &fx);
    let place = |f: a11y_probe::Facts| (f.level, f.position_in_set, f.size_of_set, f.expanded);
    assert_eq!(
        place(a11y(id("entry", &alpha))),
        (Some(1), Some(1), Some(5), Some(true))
    );
    // alpha holds inner/, one.txt, two.txt.
    assert_eq!(
        place(a11y(id("entry", &alpha.join("one.txt")))),
        (Some(2), Some(2), Some(3), None)
    );
}

#[gpui_kit::test]
fn list_peek_state_is_a_tree_item_one_level_below_its_folder(cx: &mut TestAppContext) {
    // `ListPeekState.svelte`: a never-selected tree item at the peek's
    // depth + 1 (`folder-peek-list.spec.ts`: level 3 in a depth-1 peek).
    let fx = fixture_with(cx, |root| {
        fs::create_dir(root.join("alpha/hollow")).unwrap()
    });
    run(cx, &fx, CommandId::ViewList);
    let alpha = fx.root.join("alpha");
    click(cx, &fx, id("caret", &alpha));
    click(cx, &fx, id("caret", &alpha.join("hollow")));
    record_a11y(cx, &fx);
    let state = a11y(id("peek-state", &alpha.join("hollow")));
    assert_eq!(
        (
            state.role,
            state.label.as_deref(),
            state.level,
            state.selected,
            state.expanded
        ),
        (
            Some(Role::TreeItem),
            Some("Empty folder"),
            Some(3),
            Some(false),
            None
        )
    );
}

#[gpui_kit::test]
fn details_and_tiles_peek_states_read_as_status_messages(cx: &mut TestAppContext) {
    // `DetailsView.svelte` and `TilePanel.svelte` give the message
    // `role="status"`; neither makes it a tree item.
    let fx = fixture(cx);
    let beta = fx.root.join("beta");
    run(cx, &fx, CommandId::ViewDetails);
    click(cx, &fx, id("caret", &beta));
    record_a11y(cx, &fx);
    let state = a11y(id("peek-state", &beta));
    assert_eq!(
        (state.role, state.label.as_deref(), state.level),
        (Some(Role::Status), Some("Empty folder"), None)
    );
    // beta stays open in Tiles, as a panel.
    run(cx, &fx, CommandId::ViewTiles);
    record_a11y(cx, &fx);
    let state = a11y(id("tile-panel-state", &beta));
    assert_eq!(
        (state.role, state.label.as_deref()),
        (Some(Role::Status), Some("Empty folder"))
    );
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

/// Opens alpha, beta and big (columns 0, 1, 2) in Tiles: alpha takes the
/// band below the row and beta the band above, so big's panel is stacked
/// under the row, its ribbon running round alpha's panel.
/// `TilePanel.svelte`'s label draws its folder's own `FileIcon`: a peeked
/// git repository shows the repo icon, as its tile does (peek-tiles-stacked,
/// 2026-12-20: GPUI drew a plain folder for explorer-demo-repo).
#[gpui_kit::test]
fn a_stacked_panels_label_draws_its_folders_own_icon(cx: &mut TestAppContext) {
    // The sprites drawn in `big`'s panel label and in its tile.
    let art = |cx: &mut TestAppContext, fx: &Fixture| {
        three_tiles_panels(cx, fx, false);
        let big = fx.root.join("big");
        [id("tile-panel-label", &big), id("entry", &big)].map(|el| {
            let b = bounds(cx, fx, el);
            cx.update_window(fx.handle, |_, w, _| {
                let k = w.scale_factor();
                w.painted_images()
                    .into_iter()
                    .filter(|sp| {
                        let (x, y) = (sp.bounds.origin.x.0 / k, sp.bounds.origin.y.0 / k);
                        x >= f32::from(b.left()) - 0.5
                            && x <= f32::from(b.right())
                            && y >= f32::from(b.top()) - 0.5
                            && y <= f32::from(b.bottom())
                    })
                    .map(|sp| format!("{:?}", sp.tile.tile_id))
                    .collect::<Vec<_>>()
            })
            .unwrap()
        })
    };
    let plain = fixture(cx);
    let [folder_label, folder_tile] = art(cx, &plain);
    let repo = fixture_with(cx, |root| {
        let init = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(root.join("big"))
            .status()
            .unwrap();
        assert!(init.success(), "git init");
    });
    let [repo_label, repo_tile] = art(cx, &repo);
    assert_ne!(
        folder_tile, repo_tile,
        "the fixture's repo tile draws the repo icon"
    );
    assert_eq!(repo_label.len(), 1, "one icon in the label: {repo_label:?}");
    assert_ne!(
        folder_label, repo_label,
        "the repo's label draws the repo icon, not a plain folder"
    );
}

fn three_tiles_panels(cx: &mut TestAppContext, fx: &Fixture, spring_big: bool) {
    run(cx, fx, CommandId::ViewTiles);
    for name in ["alpha", "beta"] {
        toggle(cx, fx, &fx.root.join(name));
    }
    if !spring_big {
        toggle(cx, fx, &fx.root.join("big"));
    }
}

fn outline_hot(cx: &mut TestAppContext, fx: &Fixture, path: &Path) -> bool {
    let path = s(path);
    fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).tile_outline_hot(&path)
    })
}

/// `folder-peek-tiles.spec.ts` "a stacked panel's label" and "outlines
/// paint the contour, accent, fill, ribbon and parent highlight" (#1241,
/// spec §9.4): a stacked panel's outline rises from its label through a
/// ribbon round the panel between to its parent tile's highlight, and
/// hovering the ribbon emphasizes it.
#[gpui_kit::test]
fn a_stacked_tiles_panel_joins_its_parent_tile_through_a_ribbon(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    three_tiles_panels(cx, &fx, false);
    let (alpha, big) = (fx.root.join("alpha"), fx.root.join("big"));
    let sides = pane(cx, &fx, |p| p.peek.tile_sides.clone());
    assert_eq!(
        sides.get(&s(&big)),
        Some(&explorer_gpui::domain::tile_panels::BandSide::Stacked),
        "{sides:?}"
    );
    let tile = bounds(cx, &fx, id("entry", &big));
    let label = bounds(cx, &fx, id("tile-panel-label", &big));
    let panel = bounds(cx, &fx, id("tile-panel", &big));
    let below = bounds(cx, &fx, id("tile-panel", &alpha));
    let ribbon = bounds(cx, &fx, id("tile-ribbon", &big));
    let outline = bounds(cx, &fx, id("tile-outline", &big));
    // From the parent tile's row bottom (`rowTop + tileHeight`,
    // `tile-panel-outline.ts:192`; `tileHeight = rowHeight - gap`,
    // `tile-panels.ts:519`: 103px for Small) to the label's top edge. The
    // tile's box runs 2px further (its 1px top edge and 3px underline,
    // `TileSurface.svelte:58-65`), as in the WebView.
    let row_bottom = tile.top() + px(103.);
    assert!(near(ribbon.top(), row_bottom, 1.0), "{ribbon:?} {tile:?}");
    assert!(
        near(ribbon.bottom(), label.top(), 1.0),
        "{ribbon:?} {label:?}"
    );
    assert!(
        label.bottom() <= panel.top() + px(1.),
        "{label:?} {panel:?}"
    );
    // It leaves under the tile, and its channel runs past alpha's panel
    // (which lies under big's tile) at least 12px clear of it.
    assert!(below.left() < tile.center().x && below.right() > tile.center().x);
    assert!(ribbon.left() < tile.right() && ribbon.left() > tile.left());
    let channel = ribbon.right() - px(4.5);
    // (Element bounds snap to whole pixels.)
    assert!(channel >= below.right() + px(11.), "{ribbon:?} {below:?}");
    // The panel's turn of the row leaves room for the bend above alpha's panel.
    assert!(
        below.top() - row_bottom >= px(76. - 1.),
        "{tile:?} {below:?}"
    );
    // One contour: the parent highlight round the tile down to the panel.
    assert!(near(outline.top(), tile.top(), 1.0), "{outline:?} {tile:?}");
    assert!(
        near(outline.bottom(), panel.bottom(), 1.0),
        "{outline:?} {panel:?}"
    );
    assert!(
        outline.right() >= ribbon.right() - px(1.),
        "{outline:?} {ribbon:?}"
    );
    // Hovering the ribbon emphasizes the outline; leaving it quiets it.
    assert!(!outline_hot(cx, &fx, &big));
    let on = point(channel, (below.top() + below.bottom()) / 2.);
    hover(cx, &fx, on);
    assert!(
        outline_hot(cx, &fx, &big),
        "the ribbon is hovered at {on:?}"
    );
    assert!(!outline_hot(cx, &fx, &alpha));
    hover(cx, &fx, point(channel + px(20.), on.y));
    assert!(!outline_hot(cx, &fx, &big), "beside the 14px stroke");
    // Closed from its label, the ribbon goes with the panel.
    click(cx, &fx, id("tile-panel-close", &big));
    assert!(find(cx, &fx, id("tile-ribbon", &big)).is_none());
}

/// `folder-peek-spring-load.spec.ts` "tiles: a stacked temporary panel is
/// reachable through the channel around its ribbon, and the ribbon takes a
/// drop" (#1242): from the tile down the channel either side of the ribbon
/// the pointer stays inside the peek, and a drop on the ribbon lands in its
/// folder.
#[gpui_kit::test]
fn a_stacked_spring_panel_is_reachable_along_its_ribbon_which_takes_a_drop(
    cx: &mut TestAppContext,
) {
    let fx = fixture_with(cx, |root| fs::write(root.join("drag-me.txt"), "d").unwrap());
    three_tiles_panels(cx, &fx, true);
    let (alpha, big) = (fx.root.join("alpha"), fx.root.join("big"));
    let from = centre(cx, &fx, id("entry", &fx.root.join("drag-me.txt")));
    let over = centre(cx, &fx, id("entry", &big));
    hold_drag(cx, &fx, from, over);
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&big)]);
    assert!(find(cx, &fx, id("tile-panel", &big)).is_some());
    let tile = bounds(cx, &fx, id("entry", &big));
    let ribbon = bounds(cx, &fx, id("tile-ribbon", &big));
    let below = bounds(cx, &fx, id("tile-panel", &alpha));
    let channel = ribbon.right() - px(4.5);
    assert!(channel > below.right(), "{ribbon:?} {below:?}");
    // Down from the tile along the ribbon's first run, then down the
    // channel to the label, 20px either side of the ribbon (alpha's panel
    // bounds the channel on the left): never outside the peek.
    let inside = |cx: &mut TestAppContext, at: Point<Pixels>| {
        held_move(cx, &fx, at);
        assert_eq!(spring_open(cx, &fx), [s(&big)], "inside the peek at {at:?}");
    };
    let start = ribbon.left() + px(4.5);
    // (Inside the tile's own border, which takes no drag.)
    let right = f32::from(tile.right() - px(2.) - start).min(20.);
    for offset in [-20., 0., right] {
        let mut y = tile.bottom() - px(4.);
        while y < tile.bottom() + px(30.) {
            inside(cx, point(start + px(offset), y));
            y += px(6.);
        }
    }
    let left = f32::from(channel - below.right() - px(2.)).min(20.);
    for offset in [-left, 0., 20.] {
        let mut y = tile.bottom() + px(40.);
        while y < ribbon.bottom() {
            inside(cx, point(channel + px(offset), y));
            y += px(12.);
        }
    }
    // The label is part of the panel.
    let label = bounds(cx, &fx, id("tile-panel-label", &big));
    inside(cx, point(label.left() + px(60.), label.center().y));
    // Over alpha's panel the point is alpha's, not big's peek.
    held_move(cx, &fx, point(below.right() - px(10.), below.center().y));
    assert!(
        spring_open(cx, &fx).is_empty(),
        "alpha's panel is outside it"
    );
    held_move(cx, &fx, over);
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&big)]);
    // It holds open on the channel, and a drop on the ribbon lands in big.
    let on = point(channel, (below.top() + below.bottom()) / 2.);
    held_move(cx, &fx, on);
    advance(cx, &fx, 700);
    assert_eq!(spring_open(cx, &fx), [s(&big)], "holds open");
    release(cx, &fx, on);
    settle(cx, &fx);
    assert!(big.join("drag-me.txt").is_file(), "dropped into big");
    assert!(!fx.root.join("drag-me.txt").exists());
    assert!(spring_open(cx, &fx).is_empty(), "the drop closes it");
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

// ── Batch FP: filter, loading, Open action, watches ────────────────────────

fn filter(cx: &mut TestAppContext, fx: &Fixture, query: &str) {
    keys(cx, fx, "ctrl-f");
    cx.simulate_input(fx.handle, query);
    settle(cx, fx);
}

/// `folder-peek-filter.spec.ts` (#1510), in every view: a folder whose name
/// does not match stays for a deeper match, its peek shows only the path to
/// it, and closing the filter restores every row of the open peeks.
#[gpui_kit::test]
fn the_filter_keeps_the_path_to_a_deeper_match_in_every_view(cx: &mut TestAppContext) {
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        let fx = fixture(cx);
        run(cx, &fx, view);
        let alpha = fx.root.join("alpha");
        if view != CommandId::ViewTiles {
            filter(cx, &fx, "deep");
            assert_eq!(
                rows(cx, &fx),
                ["alpha"],
                "{view:?}: only the path to deep.txt"
            );
            fx.ws.update(cx, |ws, cx| {
                ws.active_pane()
                    .update(cx, |p, cx| p.toggle_peek(&s(&alpha), cx))
            });
            settle(cx, &fx);
            assert_eq!(rows(cx, &fx), ["alpha", "alpha/inner"], "{view:?}");
            fx.ws.update(cx, |ws, cx| {
                ws.active_pane()
                    .update(cx, |p, cx| p.toggle_peek(&s(&alpha.join("inner")), cx))
            });
            settle(cx, &fx);
            assert_eq!(
                rows(cx, &fx),
                ["alpha", "alpha/inner", "alpha/inner/deep.txt"],
                "{view:?}"
            );
            assert!(find(cx, &fx, id("entry", &alpha.join("inner/deep.txt"))).is_some());
            assert!(find(cx, &fx, id("entry", &alpha.join("one.txt"))).is_none());
        } else {
            // Tiles panels open top-level folders only: the panel lists the
            // kept subfolder and none of the non-matching files.
            fx.ws.update(cx, |ws, cx| {
                ws.active_pane()
                    .update(cx, |p, cx| p.toggle_peek(&s(&alpha), cx))
            });
            settle(cx, &fx);
            assert!(find(cx, &fx, id("entry", &alpha.join("one.txt"))).is_some());
            filter(cx, &fx, "deep");
            assert_eq!(rows(cx, &fx), ["alpha", "alpha/inner"], "{view:?}");
            let panel = bounds(cx, &fx, id("tile-panel", &alpha));
            let inner = bounds(cx, &fx, id("entry", &alpha.join("inner")));
            assert!(panel.contains(&inner.center()), "{panel:?} {inner:?}");
            assert!(find(cx, &fx, id("entry", &alpha.join("one.txt"))).is_none());
        }
        // Closing the filter restores the open peeks' every entry.
        keys(cx, &fx, "escape");
        let all = rows(cx, &fx);
        for want in ["alpha/one.txt", "alpha/two.txt", "beta", "notes.txt"] {
            assert!(
                all.contains(&want.to_string()),
                "{view:?}: {want} in {all:?}"
            );
        }
    }
}

fn set_latency(cx: &mut TestAppContext, ms: u64) {
    cx.update(|cx| {
        cx.global_mut::<AppState>().listing_latency = std::time::Duration::from_millis(ms)
    });
}

fn advance(cx: &mut TestAppContext, fx: &Fixture, ms: u64) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(ms));
    settle(cx, fx);
}

/// `folder-peek-loading.spec.ts` (#1509): an instant listing never shows
/// "Loading…"; a slow one shows it only after 150ms, then its result; a
/// reopened peek paints its remembered listing while a slow read
/// revalidates it.
#[gpui_kit::test]
fn a_slow_peek_listing_says_loading_only_after_150ms(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let alpha = fx.root.join("alpha");
    let loading =
        |cx: &mut TestAppContext, fx: &Fixture| texts(cx, fx).iter().any(|t| t == "Loading…");
    click(cx, &fx, id("caret", &alpha));
    assert!(rows(cx, &fx).contains(&"alpha/one.txt".to_string()));
    assert!(!loading(cx, &fx), "an instant listing shows no Loading row");
    // Collapse and reopen with a slow disk: the remembered rows show at once
    // and no Loading row appears while the read revalidates them.
    click(cx, &fx, id("caret", &alpha));
    set_latency(cx, 1500);
    click(cx, &fx, id("caret", &alpha));
    assert!(
        rows(cx, &fx).contains(&"alpha/one.txt".to_string()),
        "#1509"
    );
    for _ in 0..4 {
        advance(cx, &fx, 100);
        assert!(!loading(cx, &fx), "a remembered listing never says Loading");
        assert!(rows(cx, &fx).contains(&"alpha/one.txt".to_string()));
    }
    advance(cx, &fx, 1200);
    // A folder never listed: quiet until 150ms, then Loading, then Empty.
    set_latency(cx, 600);
    let beta = fx.root.join("beta");
    click(cx, &fx, id("caret", &beta));
    advance(cx, &fx, 140);
    assert!(!loading(cx, &fx), "not before 150ms");
    advance(cx, &fx, 20);
    assert!(loading(cx, &fx), "after 150ms: {:?}", texts(cx, &fx));
    advance(cx, &fx, 500);
    assert!(!loading(cx, &fx));
    assert!(texts(cx, &fx).iter().any(|t| t == "Empty folder"));
}

fn hover(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>) {
    pointer(
        cx,
        fx,
        MouseMoveEvent {
            position: at,
            pressed_button: None,
            modifiers: Modifiers::default(),
        }
        .to_platform_input(),
    );
}

/// `peek-refinements.spec.ts` and `folder-peek-caret-option.spec.ts`
/// (#1316, #1359): with carets off a hovered folder shows Open at the right
/// end of Details' Name column (0-8px inside the header's column edge; the
/// spec allows up to 26) and at the List row's edge (7-10px in); a long name truncates before it; resizing the Name column
/// moves Open with the column, and Open navigates.
#[gpui_kit::test]
fn the_caretless_open_action_sits_at_the_name_end_and_follows_its_column(cx: &mut TestAppContext) {
    let long = "a folder whose name is far too long to fit in a narrow Name column at all";
    let fx = fixture_with(cx, |root| fs::create_dir(root.join(long)).unwrap());
    settings(cx, &fx, |s| s.folder_peek_carets = false);
    let folder = fx.root.join(long);
    for view in [CommandId::ViewDetails, CommandId::ViewList] {
        run(cx, &fx, view);
        let row = bounds(cx, &fx, id("entry", &folder));
        hover(cx, &fx, row.center());
        let open = bounds(cx, &fx, id("peek-open", &folder));
        let edge = if view == CommandId::ViewDetails {
            // The Name column ends at its separator.
            bounds(cx, &fx, "resize-0").center().x
        } else {
            row.right()
        };
        let gap = f32::from(edge - open.right());
        let (lo, hi) = if view == CommandId::ViewDetails {
            (0.0, 8.5)
        } else {
            (7.0, 10.5)
        };
        assert!(
            gap >= lo && gap <= hi,
            "{view:?}: Open {gap}px from the edge"
        );
        // The name is clipped before the button, which stays inside the row.
        let name = cx
            .update_window(fx.handle, |_, w, _| {
                gpui_kit::base::test_support::texts(w)
                    .into_iter()
                    .find(|t| t.text() == long)
                    .map(|t| t.bounds())
            })
            .unwrap()
            .expect("the name is drawn");
        assert!(
            name.right() <= open.left() + px(0.5),
            "{view:?}: {name:?} {open:?}"
        );
        assert!(open.right() <= row.right(), "{view:?}");
    }
    // Details: dragging the Name column wider moves Open right with it.
    run(cx, &fx, CommandId::ViewDetails);
    let row = bounds(cx, &fx, id("entry", &folder));
    hover(cx, &fx, row.center());
    let before = bounds(cx, &fx, id("peek-open", &folder));
    let handle = bounds(cx, &fx, "resize-0").center();
    cx.update_window(fx.handle, |_, w, cx| {
        w.drag(handle, point(handle.x + px(120.), handle.y), cx)
    })
    .unwrap();
    settle(cx, &fx);
    hover(cx, &fx, row.center());
    let after = bounds(cx, &fx, id("peek-open", &folder));
    assert!(
        near(after.left(), before.left() + px(120.), 2.0),
        "{before:?} -> {after:?}"
    );
    let column_end = bounds(cx, &fx, "resize-0").center().x;
    let gap = f32::from(column_end - after.right());
    assert!((0.0..=8.5).contains(&gap), "{gap}");
    click(cx, &fx, id("peek-open", &folder));
    assert_eq!(pane(cx, &fx, |st| st.path().to_string()), s(&folder));
}

/// `folder-peek-interactions.spec.ts` "Tab and Shift+Tab never stop on a
/// caret": a caret is a pointer control, never a tab stop, so Tab from a
/// row never lands where Space or Enter would toggle a peek.
#[gpui_kit::test]
fn tab_never_stops_on_a_caret(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let alpha = fx.root.join("alpha");
    click(cx, &fx, id("caret", &alpha));
    click(cx, &fx, id("entry", &alpha));
    let focused_is_caret = |cx: &mut TestAppContext, fx: &Fixture| {
        cx.update_window(fx.handle, |_, w, _| {
            ["alpha", "alpha/inner", "beta", "big"].iter().any(|name| {
                let caret = id("caret", &fx.root.join(name));
                w.try_find(caret).and_then(|e| e.focused()) == Some(true)
            })
        })
        .unwrap()
    };
    for key in ["tab", "shift-tab", "shift-tab", "tab", "tab"] {
        keys(cx, &fx, key);
        assert!(!focused_is_caret(cx, &fx), "{key}");
    }
    click(cx, &fx, id("entry", &alpha));
    keys(cx, &fx, "shift-tab");
    assert!(!focused_is_caret(cx, &fx));
    // Space or Enter where Tab left the keys never closed the peek.
    keys(cx, &fx, "space");
    assert!(rows(cx, &fx).contains(&"alpha/one.txt".to_string()));
}

fn toggle(cx: &mut TestAppContext, fx: &Fixture, path: &Path) {
    let path = s(path);
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane()
            .update(cx, |p, cx| p.toggle_peek(&path, cx))
    });
    settle(cx, fx);
}

/// `e2e-tauri/specs/folder-peek-watch.spec.ts` and #1260: the 16 newest
/// open peeks hold watches; a watched peek re-lists on its own change; a
/// peek past the cap has no watch of its own, yet a root notification
/// re-lists it (no lease does not mean no refresh); a removed open folder
/// leaves the expanded set; collapsing releases every peek watch.
#[gpui_kit::test]
fn the_newest_sixteen_peeks_are_watched_and_a_root_change_refreshes_the_rest(
    cx: &mut TestAppContext,
) {
    let fx = fixture_with(cx, |root| {
        for i in 0..17 {
            fs::create_dir(root.join(format!("folder-{i:02}"))).unwrap();
        }
    });
    run(cx, &fx, CommandId::ViewDetails);
    let folder = |i: usize| fx.root.join(format!("folder-{i:02}"));
    for i in 0..17 {
        toggle(cx, &fx, &folder(i));
    }
    assert_eq!(fx.watcher.live(&folder(0)), 0, "the oldest is past the cap");
    for i in 1..17 {
        assert_eq!(fx.watcher.live(&folder(i)), 1, "folder-{i:02} is watched");
    }
    // A watched peek re-lists on its own notification, after the debounce.
    fs::write(folder(16).join("created.txt"), "").unwrap();
    assert_eq!(fx.watcher.changed(&folder(16)), 1);
    advance(cx, &fx, 200);
    assert!(rows(cx, &fx).contains(&"folder-16/created.txt".to_string()));
    // The unwatched one is reached through its ancestor's notification.
    fs::write(folder(0).join("ancestor-refresh.txt"), "").unwrap();
    assert_eq!(fx.watcher.changed(&folder(0)), 0, "no lease of its own");
    assert!(fx.watcher.changed(&fx.root) >= 1);
    advance(cx, &fx, 3000);
    assert!(
        rows(cx, &fx).contains(&"folder-00/ancestor-refresh.txt".to_string()),
        "{:?}",
        rows(cx, &fx)
    );
    // A removed open folder leaves the listing and the expanded set.
    fs::remove_dir_all(folder(16)).unwrap();
    fx.watcher.changed(&fx.root);
    advance(cx, &fx, 3000);
    assert!(!rows(cx, &fx).iter().any(|r| r.starts_with("folder-16")));
    let open = pane(cx, &fx, |st| st.peek.expanded.paths());
    assert!(!open.contains(&s(&folder(16))), "{open:?}");
    // Collapsing everything releases the peek watches.
    run(cx, &fx, CommandId::CollapseAllPeeks);
    for i in 0..16 {
        assert_eq!(fx.watcher.live(&folder(i)), 0, "folder-{i:02} released");
    }
}

/// SUB-2: a peek that takes a watch another peek let go (past the cap
/// until then) is read again once watched, so a change it could not hear
/// shows.
#[gpui_kit::test]
fn a_peek_taking_a_released_watch_reads_what_it_missed(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |root| {
        for i in 0..17 {
            fs::create_dir(root.join(format!("folder-{i:02}"))).unwrap();
        }
    });
    run(cx, &fx, CommandId::ViewDetails);
    let folder = |i: usize| fx.root.join(format!("folder-{i:02}"));
    for i in 0..17 {
        toggle(cx, &fx, &folder(i));
    }
    assert_eq!(fx.watcher.live(&folder(0)), 0, "past the cap");
    fs::write(folder(0).join("missed.txt"), "").unwrap();
    toggle(cx, &fx, &folder(16));
    advance(cx, &fx, 500);
    assert_eq!(fx.watcher.live(&folder(0)), 1, "it took the watch");
    assert!(
        rows(cx, &fx).contains(&"folder-00/missed.txt".to_string()),
        "{:?}",
        rows(cx, &fx)
    );
}

/// SUB-2: a refused peek watch asked for again reads its folder when it
/// then registers, so a change made while it was refused shows.
#[gpui_kit::test]
fn a_refused_peek_watch_reads_again_once_it_registers(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |root| {
        fs::create_dir(root.join("slow")).unwrap();
        fs::write(root.join("slow/inner.txt"), "").unwrap();
        fs::create_dir(root.join("other")).unwrap();
    });
    run(cx, &fx, CommandId::ViewDetails);
    let slow = fx.root.join("slow");
    fx.watcher.refuse(&slow, true);
    toggle(cx, &fx, &slow);
    advance(cx, &fx, 500);
    assert!(rows(cx, &fx).contains(&"slow/inner.txt".to_string()));
    fs::write(slow.join("unheard.txt"), "").unwrap();
    fx.watcher.refuse(&slow, false);
    toggle(cx, &fx, &fx.root.join("other"));
    advance(cx, &fx, 500);
    assert_eq!(fx.watcher.live(&slow), 1);
    assert!(
        rows(cx, &fx).contains(&"slow/unheard.txt".to_string()),
        "{:?}",
        rows(cx, &fx)
    );
}

fn ctrl_click(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) {
    let at = bounds(cx, fx, id).center();
    let ctrl = Modifiers {
        control: true,
        ..Modifiers::default()
    };
    pointer(
        cx,
        fx,
        MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: ctrl,
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    pointer(
        cx,
        fx,
        MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: ctrl,
            click_count: 1,
        }
        .to_platform_input(),
    );
}

fn zips(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(".zip"))
        .collect()
}

/// `folder-peek-interactions.spec.ts` "compressing same-named children of
/// two peeks is refused before any archive is written" (`archiveRoots`).
#[gpui_kit::test]
fn compressing_same_named_children_of_two_peeks_is_refused(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |root| fs::write(root.join("big/one.txt"), "b").unwrap());
    run(cx, &fx, CommandId::ViewDetails);
    let (alpha, big) = (fx.root.join("alpha"), fx.root.join("big"));
    toggle(cx, &fx, &alpha);
    toggle(cx, &fx, &big);
    click(cx, &fx, id("entry", &alpha.join("one.txt")));
    ctrl_click(cx, &fx, id("entry", &big.join("one.txt")));
    assert_eq!(selected(cx, &fx), ["alpha/one.txt", "big/one.txt"]);
    let toasts = record_toasts(cx, &fx);
    cx.dispatch_action(fx.handle, explorer_gpui::ui::menus::CompressSelection);
    settle(cx, &fx);
    assert!(
        toasts
            .borrow()
            .iter()
            .any(|(k, m)| *k == ToastKind::Error && m == "Selected items have the same name"),
        "{:?}",
        toasts.borrow()
    );
    for dir in [&fx.root, &alpha, &big] {
        assert_eq!(zips(dir), Vec::<String>::new(), "no archive in {dir:?}");
    }
}

/// Tabs until the element `id` holds the keyboard focus (at most 40 stops).
fn tab_to(cx: &mut TestAppContext, fx: &Fixture, id: SharedString) {
    for _ in 0..40 {
        let focused = cx
            .update_window(fx.handle, |_, w, _| {
                w.try_find(id.clone()).and_then(|e| e.focused())
            })
            .unwrap();
        if focused == Some(true) {
            return;
        }
        keys(cx, fx, "tab");
    }
    panic!("{id} is no Tab stop");
}

/// `folder-peek-list.spec.ts` "the grip resizes in whole rows, … is
/// remembered and never exceeds a column": a List card's grip is a Tab
/// stop; arrows step one row, Home/End jump to one row and the most the
/// column allows; the height is remembered across close and reopen; a
/// pointer press on it leaves focus and selection where they were.
#[gpui_kit::test]
fn a_list_cards_grip_is_a_keyboard_separator_and_its_height_is_remembered(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewList);
    let big = fx.root.join("big");
    click(cx, &fx, id("caret", &big));
    let card =
        |cx: &mut TestAppContext| f32::from(bounds(cx, &fx, id("list-card", &big)).size.height);
    assert!((card(cx) - 180.0).abs() < 0.5, "six rows");
    // A press on the grip does not move focus off the selected row.
    click(cx, &fx, id("entry", &fx.root.join("alpha")));
    let grip = bounds(cx, &fx, id("list-grip", &big)).center();
    pointer(
        cx,
        &fx,
        MouseDownEvent {
            button: MouseButton::Left,
            position: grip,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    pointer(
        cx,
        &fx,
        MouseUpEvent {
            button: MouseButton::Left,
            position: grip,
            modifiers: Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input(),
    );
    assert_eq!(selected(cx, &fx), ["alpha"]);
    keys(cx, &fx, "down");
    assert_eq!(selected(cx, &fx), ["beta"], "the list kept the keys");
    tab_to(cx, &fx, id("list-grip", &big));
    keys(cx, &fx, "down");
    assert!((card(cx) - 210.0).abs() < 0.5, "one row more: {}", card(cx));
    keys(cx, &fx, "home");
    assert!((card(cx) - 30.0).abs() < 0.5, "one row: {}", card(cx));
    keys(cx, &fx, "end");
    assert!(
        (card(cx) - 300.0).abs() < 0.5,
        "all ten rows fit: {}",
        card(cx)
    );
    keys(cx, &fx, "up");
    assert!((card(cx) - 270.0).abs() < 0.5);
    assert_eq!(
        selected(cx, &fx),
        ["beta"],
        "grip keys never move the selection"
    );
    // Remembered across close and reopen.
    click(cx, &fx, id("caret", &big));
    click(cx, &fx, id("caret", &big));
    assert!((card(cx) - 270.0).abs() < 0.5, "remembered: {}", card(cx));
}

/// A pointer drag of a List card's grip resizes it in whole rows of travel,
/// between one row and what its column allows, and the selection stays.
#[gpui_kit::test]
fn a_list_cards_grip_drags_its_height_in_whole_rows(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewList);
    let big = fx.root.join("big");
    click(cx, &fx, id("caret", &big));
    let before = selected(cx, &fx);
    let height =
        |cx: &mut TestAppContext| f32::from(bounds(cx, &fx, id("list-card", &big)).size.height);
    let drag_by = |cx: &mut TestAppContext, dy: f32| {
        let from = bounds(cx, &fx, id("list-grip", &big)).center();
        drag(cx, &fx, from, point(from.x, from.y + px(dy)));
    };
    assert!((height(cx) - 180.0).abs() < 0.5, "six rows");
    drag_by(cx, 70.0);
    assert!((height(cx) - 240.0).abs() < 0.5, "two more: {}", height(cx));
    drag_by(cx, -40.0);
    assert!((height(cx) - 210.0).abs() < 0.5, "one less: {}", height(cx));
    drag_by(cx, -12.0);
    assert!((height(cx) - 210.0).abs() < 0.5, "under half a row: none");
    drag_by(cx, -400.0);
    assert!((height(cx) - 30.0).abs() < 0.5, "one row: {}", height(cx));
    drag_by(cx, 600.0);
    assert!((height(cx) - 300.0).abs() < 0.5, "all ten: {}", height(cx));
    assert_eq!(selected(cx, &fx), before);
}

/// PS-39a (`TilePanelGrip.svelte`, `gripKeyHeight`): a Tiles panel's grip
/// is a Tab stop; Up/Down move its far edge one tile row, Home/End set the
/// least and most the band can show.
#[gpui_kit::test]
fn a_tile_panels_grip_is_a_keyboard_separator(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |root| {
        for i in 10..40 {
            fs::write(root.join(format!("big/f{i:02}.txt")), "").unwrap();
        }
    });
    run(cx, &fx, CommandId::ViewTiles);
    let big = fx.root.join("big");
    click(cx, &fx, id("caret", &big));
    let height =
        |cx: &mut TestAppContext| f32::from(bounds(cx, &fx, id("tile-panel", &big)).size.height);
    let start = height(cx);
    tab_to(cx, &fx, id("tile-panel-grip", &big));
    keys(cx, &fx, "up");
    let shorter = height(cx);
    assert!(
        shorter < start - 90.0 && shorter > start - 120.0,
        "one tile row less: {start} -> {shorter}"
    );
    keys(cx, &fx, "down");
    assert!((height(cx) - start).abs() < 1.0, "and back: {}", height(cx));
    keys(cx, &fx, "home");
    let least = height(cx);
    assert!(least < shorter && least > 60.0, "one row: {least}");
    keys(cx, &fx, "end");
    let most = height(cx);
    assert!(most > start, "the most it shows: {most}");
    keys(cx, &fx, "down");
    assert!((height(cx) - most).abs() < 0.5, "End is a bound");
}

/// `executeCommand` refuses a command whose `when` is false, however it is
/// started: with Folder Peek on, List has no column count to set, so Set
/// List View Column Count does nothing from its key or a programmatic run.
#[gpui_kit::test]
fn an_unavailable_command_does_nothing_from_its_key_or_a_run(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewList);
    let key = explorer_gpui::domain::commands::spec(CommandId::SetListColumns).key;
    cx.update(|cx| {
        AppState::set_keybindings(
            cx,
            [(key.to_string(), Some("Ctrl+Alt+K".to_string()))]
                .into_iter()
                .collect(),
        )
    });
    settle(cx, &fx);
    let picker_open =
        |cx: &mut TestAppContext| cx.read(|cx| fx.ws.read(cx).option_picker().is_some());
    keys(cx, &fx, "ctrl-alt-k");
    assert!(
        !picker_open(cx),
        "the key is refused while Folder Peek is on"
    );
    run(cx, &fx, CommandId::SetListColumns);
    assert!(!picker_open(cx), "a run is refused while Folder Peek is on");

    settings(cx, &fx, |s| s.folder_peek = false);
    keys(cx, &fx, "ctrl-alt-k");
    assert!(
        picker_open(cx),
        "the key opens the picker with Folder Peek off"
    );
    keys(cx, &fx, "escape");
    assert!(!picker_open(cx));
    run(cx, &fx, CommandId::SetListColumns);
    assert!(picker_open(cx), "a run opens it with Folder Peek off");
}

// ── Spring-loaded peeks (#1242) ─────────────────────────────────────────────

fn centre(cx: &mut TestAppContext, fx: &Fixture, el: SharedString) -> Point<Pixels> {
    bounds(cx, fx, el).center()
}

fn held_move(cx: &mut TestAppContext, fx: &Fixture, to: Point<Pixels>) {
    pointer(
        cx,
        fx,
        MouseMoveEvent {
            position: to,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }
        .to_platform_input(),
    );
}

fn move_onto(cx: &mut TestAppContext, fx: &Fixture, el: SharedString) {
    let at = centre(cx, fx, el);
    held_move(cx, fx, at);
}

/// Presses on `from` and drags to `to` without releasing.
fn hold_drag(cx: &mut TestAppContext, fx: &Fixture, from: Point<Pixels>, to: Point<Pixels>) {
    hover(cx, fx, from);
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
        held_move(
            cx,
            fx,
            point(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f),
        );
    }
}

fn release(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>) {
    pointer(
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

fn spring_open(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    pane(cx, fx, |p| p.peek.spring.open.clone())
}

/// `folder-peek-spring-load.spec.ts` "opens after 600ms and not before,
/// without touching the expanded set or stored heights", "crossing from the
/// folder into its peek keeps it open", "a drop on a file row inside the
/// peek moves the file into the folder", and the drop ends the gesture: in
/// Details, List and Tiles.
#[gpui_kit::test]
fn holding_a_drag_on_a_folder_springs_its_peek_open_and_a_drop_inside_lands_there(
    cx: &mut TestAppContext,
) {
    let fx = fixture_with(cx, |root| fs::write(root.join("tile.txt"), "t").unwrap());
    let alpha = fx.root.join("alpha");
    for (view, child, file) in [
        (CommandId::ViewDetails, "entry", "notes.txt"),
        (CommandId::ViewList, "list-card", "zeta.md"),
        (CommandId::ViewTiles, "tile-panel", "tile.txt"),
    ] {
        run(cx, &fx, view);
        let from = centre(cx, &fx, id("entry", &fx.root.join(file)));
        let over = centre(cx, &fx, id("entry", &alpha));
        hold_drag(cx, &fx, from, over);
        advance(cx, &fx, 500);
        assert!(
            spring_open(cx, &fx).is_empty(),
            "{view:?}: not before 600ms"
        );
        advance(cx, &fx, 150);
        assert_eq!(spring_open(cx, &fx), [s(&alpha)], "{view:?}");
        let surface = if child == "entry" {
            id("entry", &alpha.join("one.txt"))
        } else {
            id(child, &alpha)
        };
        assert!(
            find(cx, &fx, surface.clone()).is_some(),
            "{view:?}: the peek shows"
        );
        assert!(
            pane(cx, &fx, |p| p.peek.expanded.is_empty()
                && p.peek.list.preferred_rows(&s(&alpha)).is_none()
                && p.peek.list.stage(&s(&alpha)).is_none()
                && p.peek.tile_heights.is_empty()),
            "{view:?}: a temporary peek is never the user's"
        );
        if child == "tile-panel" {
            // The gap between the tile and its panel belongs to no element:
            // a bridge keeps the point inside the peek (lesson 1242).
            let tile = bounds(cx, &fx, id("entry", &alpha));
            let panel = bounds(cx, &fx, id("tile-panel", &alpha));
            assert!(panel.top() > tile.bottom() + px(2.), "{tile:?} {panel:?}");
            let gap = point(tile.center().x, (tile.bottom() + panel.top()) / 2.);
            held_move(cx, &fx, gap);
            assert_eq!(spring_open(cx, &fx), [s(&alpha)], "the band gap keeps it");
        }
        // Into the peek: it stays open, and the drop lands in its folder
        // (in Tiles, dropped on the gap's bridge on the way back).
        let inside = centre(cx, &fx, surface);
        held_move(cx, &fx, inside);
        assert_eq!(
            spring_open(cx, &fx),
            [s(&alpha)],
            "{view:?}: inside keeps it"
        );
        let drop_at = if child == "tile-panel" {
            let tile = bounds(cx, &fx, id("entry", &alpha));
            let panel = bounds(cx, &fx, id("tile-panel", &alpha));
            let gap = point(tile.center().x, (tile.bottom() + panel.top()) / 2.);
            held_move(cx, &fx, gap);
            gap
        } else {
            inside
        };
        release(cx, &fx, drop_at);
        settle(cx, &fx);
        assert!(alpha.join(file).is_file(), "{view:?}: dropped into alpha");
        assert!(
            spring_open(cx, &fx).is_empty(),
            "{view:?}: the drop closes it"
        );
        assert!(find(cx, &fx, id("entry", &alpha.join("one.txt"))).is_none());
    }
}

/// "crossing from the folder into its peek keeps it open; leaving both
/// closes it", "a folder inside a temporary peek springs open in turn;
/// leaving it keeps the outer peek", and a cancelled drag closes every one.
#[gpui_kit::test]
fn leaving_a_spring_peek_closes_it_and_nested_springs_close_with_their_outer(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let alpha = fx.root.join("alpha");
    let inner = alpha.join("inner");
    let from = centre(cx, &fx, id("entry", &fx.root.join("zeta.md")));
    let to = centre(cx, &fx, id("entry", &alpha));
    hold_drag(cx, &fx, from, to);
    advance(cx, &fx, 650);
    move_onto(cx, &fx, id("entry", &inner));
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&alpha), s(&inner)]);
    assert!(find(cx, &fx, id("entry", &inner.join("deep.txt"))).is_some());
    // Back to the outer peek's rows: the inner one closes.
    move_onto(cx, &fx, id("entry", &alpha.join("two.txt")));
    assert_eq!(spring_open(cx, &fx), [s(&alpha)]);
    // Out of both: everything closes.
    let outside = centre(cx, &fx, id("entry", &fx.root.join("notes.txt")));
    held_move(cx, &fx, outside);
    assert!(spring_open(cx, &fx).is_empty());
    // Spring again, then cancel (release where nothing takes the drop).
    move_onto(cx, &fx, id("entry", &alpha));
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&alpha)]);
    held_move(cx, &fx, outside);
    move_onto(cx, &fx, id("entry", &alpha));
    release(cx, &fx, point(px(5.), px(5.)));
    settle(cx, &fx);
    assert!(spring_open(cx, &fx).is_empty(), "the drag's end closes it");
    advance(cx, &fx, 700);
    assert!(
        spring_open(cx, &fx).is_empty(),
        "no delay outlives the drag"
    );
    assert!(fx.root.join("zeta.md").is_file(), "nothing moved");
    // Navigation drops a pane's temporary peeks (lesson 1242).
    let from = centre(cx, &fx, id("entry", &fx.root.join("zeta.md")));
    let to = centre(cx, &fx, id("entry", &alpha));
    hold_drag(cx, &fx, from, to);
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&alpha)]);
    run(cx, &fx, CommandId::GoUp);
    assert!(spring_open(cx, &fx).is_empty(), "navigation clears them");
    release(cx, &fx, point(px(5.), px(5.)));
}

/// "a folder inside a panel does not spring (panels do not nest)", "with
/// Folder Peek off nothing springs open", and a dragged folder never
/// springs open over itself.
#[gpui_kit::test]
fn panels_do_not_nest_and_nothing_springs_with_folder_peek_off(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewTiles);
    let alpha = fx.root.join("alpha");
    let inner = alpha.join("inner");
    let from = centre(cx, &fx, id("entry", &fx.root.join("zeta.md")));
    let to = centre(cx, &fx, id("entry", &alpha));
    hold_drag(cx, &fx, from, to);
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&alpha)]);
    move_onto(cx, &fx, id("entry", &inner));
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&alpha)], "panels do not nest");
    release(cx, &fx, point(px(5.), px(5.)));
    settle(cx, &fx);
    // A folder dragged over itself.
    run(cx, &fx, CommandId::ViewDetails);
    let beta = centre(cx, &fx, id("entry", &fx.root.join("beta")));
    hold_drag(cx, &fx, beta, point(beta.x + px(30.), beta.y));
    advance(cx, &fx, 650);
    assert!(spring_open(cx, &fx).is_empty(), "never over itself");
    // The same drag springs another folder: the refusal was the rule.
    move_onto(cx, &fx, id("entry", &alpha));
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&alpha)], "positive control");
    release(cx, &fx, point(px(5.), px(5.)));
    settle(cx, &fx);
    // Folder Peek off.
    settings(cx, &fx, |s| s.folder_peek = false);
    let from = centre(cx, &fx, id("entry", &fx.root.join("zeta.md")));
    let to = centre(cx, &fx, id("entry", &alpha));
    hold_drag(cx, &fx, from, to);
    advance(cx, &fx, 650);
    assert!(spring_open(cx, &fx).is_empty(), "Folder Peek off");
    release(cx, &fx, point(px(5.), px(5.)));
}

/// Files dragged in from another application spring folders open too (the
/// WebView's native receiver drives the same controller), and the drop
/// inside the temporary peek copies into its folder; leaving the window
/// closes it.
#[gpui_kit::test]
fn files_dragged_in_from_the_os_spring_a_folder_open(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let alpha = fx.root.join("alpha");
    let outside = tempfile::tempdir().unwrap();
    let source = explorer_gpui::domain::wire::canonicalize(outside.path())
        .unwrap()
        .join("ext.txt");
    fs::write(&source, "ext").unwrap();
    let over = centre(cx, &fx, id("entry", &alpha));
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_event(gpui_kit::FileDropEvent::Entered {
        position: over,
        paths: gpui_kit::ExternalPaths([source.clone()].into_iter().collect()),
    });
    vcx.simulate_event(gpui_kit::FileDropEvent::Pending { position: over });
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&alpha)]);
    let inside = centre(cx, &fx, id("entry", &alpha.join("one.txt")));
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_event(gpui_kit::FileDropEvent::Pending { position: inside });
    vcx.simulate_event(gpui_kit::FileDropEvent::Submit { position: inside });
    settle(cx, &fx);
    assert_eq!(
        fs::read_to_string(alpha.join("ext.txt")).ok().as_deref(),
        Some("ext"),
        "dropped into the temporary peek's folder"
    );
    assert!(spring_open(cx, &fx).is_empty());
    // A drag that leaves the window closes its springs.
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_event(gpui_kit::FileDropEvent::Entered {
        position: over,
        paths: gpui_kit::ExternalPaths([source.clone()].into_iter().collect()),
    });
    vcx.simulate_event(gpui_kit::FileDropEvent::Pending { position: over });
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&alpha)]);
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_event(gpui_kit::FileDropEvent::Exited);
    settle(cx, &fx);
    assert!(
        spring_open(cx, &fx).is_empty(),
        "leaving the window closes it"
    );
}

/// `folder-peek-tiles.spec.ts` (RM-19): a Tiles panel fades the edges that
/// have tiles scrolled past them, as the List card does; a panel that fits
/// has none.
#[gpui_kit::test]
fn tiles_panel_edges_fade_only_where_tiles_are_scrolled_past(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |root| {
        fs::create_dir(root.join("many")).unwrap();
        for i in 0..60 {
            fs::write(root.join(format!("many/m{i:02}.txt")), "").unwrap();
        }
    });
    run(cx, &fx, CommandId::ViewTiles);
    let many = fx.root.join("many");
    click(cx, &fx, id("caret", &many));
    let panel = bounds(cx, &fx, id("tile-panel", &many));
    let bottom = bounds(cx, &fx, id("tile-panel-fade-bottom", &many));
    assert!(
        near(bottom.bottom(), panel.bottom(), 1.0),
        "{bottom:?} {panel:?}"
    );
    assert!(near(bottom.size.height, px(28.), 0.5), "{bottom:?}");
    assert!(find(cx, &fx, id("tile-panel-fade-top", &many)).is_none());
    // Scrolled to its end: the top fades, the bottom does not.
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_event(gpui_kit::ScrollEvent {
        position: panel.center(),
        delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-5000.))),
        modifiers: Modifiers::default(),
        touch_phase: gpui_kit::TouchPhase::Moved,
        source: Default::default(),
    });
    settle(cx, &fx);
    let top = bounds(cx, &fx, id("tile-panel-fade-top", &many));
    assert!(near(top.top(), panel.top(), 1.0), "{top:?} {panel:?}");
    assert!(find(cx, &fx, id("tile-panel-fade-bottom", &many)).is_none());
    // A panel that fits has no fade.
    let alpha = fx.root.join("alpha");
    click(cx, &fx, id("caret", &alpha));
    assert!(find(cx, &fx, id("tile-panel", &alpha)).is_some());
    assert!(find(cx, &fx, id("tile-panel-fade-bottom", &alpha)).is_none());
    assert!(find(cx, &fx, id("tile-panel-fade-top", &alpha)).is_none());
}

fn many_folders(root: &Path) {
    for i in 0..80 {
        fs::create_dir(root.join(format!("d{i:02}"))).unwrap();
        fs::write(root.join(format!("d{i:02}/x.txt")), "").unwrap();
    }
}

/// Review finding (lesson 1242: a spring open must never move the hovered
/// element out from under the pointer): a List folder in a column's last
/// row opens its card in the next column; its vacated slot stays inside the
/// peek, so the peek does not close and reopen under a resting pointer,
/// and a drop there lands in the folder (`springWrapBridges`).
#[gpui_kit::test]
fn a_list_folder_whose_card_wraps_stays_open_and_takes_the_drop_in_its_old_slot(
    cx: &mut TestAppContext,
) {
    let fx = fixture_with(cx, many_folders);
    run(cx, &fx, CommandId::ViewList);
    // The folder in the first column's last row.
    let names: Vec<PathBuf> = (0..80).map(|i| fx.root.join(format!("d{i:02}"))).collect();
    let mut bottom = None;
    for pair in names.windows(2) {
        let (a, b) = (
            find(cx, &fx, id("entry", &pair[0])),
            find(cx, &fx, id("entry", &pair[1])),
        );
        if let (Some(a), Some(b)) = (a, b) {
            if b.left() > a.right() {
                bottom = Some(pair[0].clone());
                break;
            }
        }
    }
    let folder = bottom.expect("a column ends at a folder");
    // Drag the folder above it in its column.
    let index: usize = s(&folder)[s(&folder).len() - 2..].parse().unwrap();
    let source = fx.root.join(format!("d{:02}", index - 1));
    let from = centre(cx, &fx, id("entry", &source));
    let over = centre(cx, &fx, id("entry", &folder));
    hold_drag(cx, &fx, from, over);
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&folder)]);
    let header = bounds(cx, &fx, id("entry", &folder));
    assert!(
        !header.contains(&over),
        "the card wrapped: {header:?} {over:?}"
    );
    // The pointer rests on the vacated slot: no close, no reopen.
    held_move(cx, &fx, over);
    advance(cx, &fx, 650);
    held_move(cx, &fx, over);
    assert_eq!(spring_open(cx, &fx), [s(&folder)], "it stays open");
    release(cx, &fx, over);
    settle(cx, &fx);
    assert!(
        folder.join(source.file_name().unwrap()).is_dir(),
        "dropped into the folder"
    );
}

/// The folders ending each List column (the flow's last-row entries), in
/// order, for `many_folders`.
fn column_bottoms(cx: &mut TestAppContext, fx: &Fixture) -> Vec<usize> {
    let mut bottoms = Vec::new();
    for i in 0..79 {
        let a = find(cx, fx, id("entry", &fx.root.join(format!("d{i:02}"))));
        let b = find(cx, fx, id("entry", &fx.root.join(format!("d{:02}", i + 1))));
        if let (Some(a), Some(b)) = (a, b) {
            if b.left() > a.right() {
                bottoms.push(i);
            }
        }
    }
    bottoms
}

fn d(fx: &Fixture, i: usize) -> PathBuf {
    fx.root.join(format!("d{i:02}"))
}

/// FP-R1 (`folder-peek-spring-load.spec.ts` R=4, `springCardFits`): a
/// temporary card that starts the next column ends it, so the row after it
/// starts the column after, level with the card and outside its bridges:
/// a drop there lands in it, and hovering it arms its own spring.
#[gpui_kit::test]
fn a_list_spring_card_that_wraps_ends_its_column_and_the_displaced_row_is_its_own(
    cx: &mut TestAppContext,
) {
    let fx = fixture_with(cx, many_folders);
    run(cx, &fx, CommandId::ViewList);
    let bottom = column_bottoms(cx, &fx)[0];
    // Two slots left below it: the card does not fit and wraps.
    let (folder, displaced) = (d(&fx, bottom - 1), d(&fx, bottom));
    let gesture = |cx: &mut TestAppContext, source: &Path| {
        let from = centre(cx, &fx, id("entry", source));
        let over = centre(cx, &fx, id("entry", &folder));
        hold_drag(cx, &fx, from, over);
        advance(cx, &fx, 650);
        assert_eq!(spring_open(cx, &fx), [s(&folder)]);
        let card = bounds(cx, &fx, id("entry", &folder));
        let row = bounds(cx, &fx, id("entry", &displaced));
        assert!(near(row.top(), card.top(), 0.5), "level: {card:?} {row:?}");
        assert!(
            row.left() > card.right(),
            "the column after: {card:?} {row:?}"
        );
        row.center()
    };
    // Sources from the next column, so column 0 keeps its rows.
    // A drop on the displaced row lands in it, not in the bridged folder.
    let first = d(&fx, bottom + 2);
    let at = gesture(cx, &first);
    release(cx, &fx, at);
    settle(cx, &fx);
    assert!(
        displaced.join(first.file_name().unwrap()).is_dir(),
        "dropped into the displaced row"
    );
    assert!(!folder.join(first.file_name().unwrap()).exists());
    assert!(spring_open(cx, &fx).is_empty());
    // Hovering it leaves the card's peek and arms its own spring.
    let second = d(&fx, bottom + 3);
    let at = gesture(cx, &second);
    held_move(cx, &fx, at);
    assert!(spring_open(cx, &fx).is_empty(), "left the card's peek");
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&displaced)]);
    release(cx, &fx, point(px(5.), px(5.)));
    settle(cx, &fx);
}

/// FP-R1 (`folder-peek-spring-load.spec.ts` "a folder in a column's last row
/// springs into the next column ... (a reveal scroll to the next column)"):
/// a wrapped temporary card in a column the viewport cuts is revealed whole;
/// the bridges span both columns, so the pointer stays inside the peek on
/// the old slot, sideways along the old row and up into the card, where a
/// drop lands in the folder.
#[gpui_kit::test]
fn a_list_spring_card_that_wraps_out_of_view_is_revealed_and_the_way_to_it_stays_inside(
    cx: &mut TestAppContext,
) {
    let fx = fixture_with(cx, many_folders);
    run(cx, &fx, CommandId::ViewList);
    let flow = bounds(cx, &fx, "list-flow");
    // The bottom of the last column wholly in view: its next column is cut.
    let bottoms = column_bottoms(cx, &fx);
    let bottom = *bottoms
        .iter()
        .rev()
        .find(|&&i| bounds(cx, &fx, id("entry", &d(&fx, i))).right() <= flow.right())
        .unwrap();
    let after = bounds(cx, &fx, id("entry", &d(&fx, bottom + 1)));
    assert!(
        after.right() > flow.right(),
        "the next column is cut: {after:?} {flow:?}"
    );
    let folder = d(&fx, bottom);
    let source = d(&fx, bottom - 1);
    let from = centre(cx, &fx, id("entry", &source));
    let slot = centre(cx, &fx, id("entry", &folder));
    hold_drag(cx, &fx, from, slot);
    advance(cx, &fx, 650);
    settle(cx, &fx);
    assert_eq!(spring_open(cx, &fx), [s(&folder)]);
    let card = bounds(cx, &fx, id("list-card", &folder));
    assert!(
        card.left() >= flow.left() - px(0.5) && card.right() <= flow.right() + px(0.5),
        "revealed: {card:?} {flow:?}"
    );
    // On the old slot (now scrolled), then sideways and up: never outside.
    held_move(cx, &fx, slot);
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&folder)], "the old slot is inside");
    // Sideways along the old row to the column gap beside the card, up its
    // channel, and into the card (`springWrapBridges`' three bands).
    let child = centre(cx, &fx, id("entry", &folder.join("x.txt")));
    let gap = card.left() - px(8.);
    let steps = 8;
    for k in 1..=steps {
        let x = slot.x + (gap - slot.x) * (k as f32 / steps as f32);
        held_move(cx, &fx, point(x, slot.y));
        assert_eq!(spring_open(cx, &fx), [s(&folder)], "sideways at {x:?}");
    }
    let mut y = slot.y;
    while y > child.y {
        held_move(cx, &fx, point(gap, y));
        assert_eq!(spring_open(cx, &fx), [s(&folder)], "up at {y:?}");
        y -= px(12.);
    }
    held_move(cx, &fx, child);
    release(cx, &fx, child);
    settle(cx, &fx);
    assert!(
        folder.join(source.file_name().unwrap()).is_dir(),
        "dropped into the folder"
    );
    assert!(spring_open(cx, &fx).is_empty());
    assert!(find(
        cx,
        &fx,
        SharedString::from(format!("list-spring-bridge-0-{}", s(&folder)))
    )
    .is_none());
}

/// Review finding: Tiles draws its plain grid and its panel layout with
/// two scrolls; a spring from a scrolled plain grid kept the hovered tile
/// under the pointer only once both share the offset.
#[gpui_kit::test]
fn a_tiles_spring_from_a_scrolled_grid_keeps_the_hovered_tile_in_place(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, many_folders);
    run(cx, &fx, CommandId::ViewTiles);
    let list = bounds(cx, &fx, "pane-1");
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_event(gpui_kit::ScrollEvent {
        position: list.center(),
        delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-600.))),
        modifiers: Modifiers::default(),
        touch_phase: gpui_kit::TouchPhase::Moved,
        source: Default::default(),
    });
    settle(cx, &fx);
    let target = (0..80)
        .map(|i| fx.root.join(format!("d{i:02}")))
        .skip(1)
        .find(|p| {
            find(cx, &fx, id("entry", p))
                .is_some_and(|b| b.top() > list.top() + px(150.) && b.bottom() < list.bottom())
        })
        .expect("a folder shown mid-grid");
    let before = bounds(cx, &fx, id("entry", &target));
    let first = fx.root.join("d00");
    assert!(
        find(cx, &fx, id("entry", &first)).is_none_or(|b| b.bottom() < list.top()),
        "the grid is scrolled"
    );
    // Drag the folder before it (beside it in the grid) onto it.
    let index: usize = s(&target)[s(&target).len() - 2..].parse().unwrap();
    let source = fx.root.join(format!("d{:02}", index - 1));
    let from = centre(cx, &fx, id("entry", &source));
    hold_drag(cx, &fx, from, before.center());
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&target)]);
    let after = bounds(cx, &fx, id("entry", &target));
    // The two layouts place a row within a few pixels of each other; the
    // scroll jumped to the top before.
    assert!(
        near(after.top(), before.top(), 6.0),
        "{before:?} -> {after:?}"
    );
    held_move(cx, &fx, before.center());
    assert_eq!(
        spring_open(cx, &fx),
        [s(&target)],
        "still under the pointer"
    );
    release(cx, &fx, point(px(5.), px(5.)));
}

/// A layout of the user's that keeps its rows 3px off the list's sides, on
/// Floating Islands: in Default the sidebar's separator reaches over them.
fn inset_rows(cx: &mut TestAppContext, fx: &Fixture) {
    let css = "/*\n * @extends floating-islands\n */\n:root { --layout-row-inset: 3px; }";
    let layouts = LayoutCatalog::new(&[("inset.css".into(), css.into())]);
    cx.update(|cx| cx.global_mut::<AppState>().layouts = layouts);
    settings(cx, fx, |s| s.layout_theme = "inset.css".into());
}

/// A layout's row inset (`--layout-row-inset`) leaves a
/// gutter beside every Details row; under a drag it still belongs to the
/// row it frames (`spring-rows.ts`: a Details row wrapper resolves like the
/// row), so crossing it inside a temporary peek keeps the peek open.
#[gpui_kit::test]
fn a_row_insets_gutter_inside_a_spring_peek_keeps_it_open(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    inset_rows(cx, &fx);
    run(cx, &fx, CommandId::ViewDetails);
    let alpha = fx.root.join("alpha");
    let from = centre(cx, &fx, id("entry", &fx.root.join("zeta.md")));
    let to = centre(cx, &fx, id("entry", &alpha));
    hold_drag(cx, &fx, from, to);
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&alpha)]);
    // The left gutter (the rows overflow the pane on the right here).
    let row = bounds(cx, &fx, id("entry", &alpha.join("two.txt")));
    let gutter = point(row.left() - px(1.5), row.center().y);
    held_move(cx, &fx, gutter);
    assert_eq!(spring_open(cx, &fx), [s(&alpha)], "the gutter keeps it");
    // A drop there lands where the row's would: in the peek's folder.
    release(cx, &fx, gutter);
    settle(cx, &fx);
    assert!(alpha.join("zeta.md").is_file(), "dropped into alpha");
    assert!(spring_open(cx, &fx).is_empty(), "the drop closes it");
}

// ── Tiles panels glide open (FP-R3) and stay anchored (FP-R4) ──────────────

/// Turns motion on (the fixture reduces it) or back off.
fn motion(cx: &mut TestAppContext, on: bool) {
    cx.update(|cx| cx.set_reduce_motion(!on));
}

/// Toggles `path`'s peek and draws one frame, before anything the toggle
/// schedules runs.
fn toggle_and_draw(cx: &mut TestAppContext, fx: &Fixture, path: &Path) {
    let path = s(path);
    let view = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    cx.update_window(fx.handle, |_, w, cx| {
        view.update(cx, |p, cx| p.toggle_peek(&path, cx));
        w.render_frame(cx);
    })
    .unwrap();
}

/// #2508: the rows a toggle moves glide there over 150ms, the panel
/// growing (or gone) between them, never drawn over one another; the
/// toggled row stays put, and nothing ticks once they arrive. Under reduced
/// motion the first frame has the settled geometry.
#[gpui_kit::test]
fn the_rows_below_a_tiles_panel_glide_to_their_places(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, many_folders);
    run(cx, &fx, CommandId::ViewTiles);
    let big = fx.root.join("big");
    let panel = id("tile-panel", &big);
    let (row, low) = (id("entry", &big), id("entry", &d(&fx, 20)));
    let closed = bounds(cx, &fx, low.clone());
    let fixed = bounds(cx, &fx, row.clone());
    // Listed once, so the first frame has its entries.
    toggle(cx, &fx, &big);
    let (open, full) = (bounds(cx, &fx, low.clone()), bounds(cx, &fx, panel.clone()));
    assert!(open.top() > closed.top() + px(100.), "{closed:?} {open:?}");
    toggle(cx, &fx, &big);

    // Reduced motion: there at once, both ways.
    toggle_and_draw(cx, &fx, &big);
    assert_eq!(bounds(cx, &fx, low.clone()), open);
    assert_eq!(bounds(cx, &fx, panel.clone()), full);
    toggle_and_draw(cx, &fx, &big);
    assert_eq!(bounds(cx, &fx, low.clone()), closed);
    settle(cx, &fx);

    motion(cx, true);
    let mut last = closed.top();
    toggle(cx, &fx, &big);
    assert_eq!(bounds(cx, &fx, low.clone()), closed, "opening starts there");
    for _ in 0..3 {
        advance(cx, &fx, 40);
        let (at, grown) = (bounds(cx, &fx, low.clone()), bounds(cx, &fx, panel.clone()));
        assert!(at.top() > last && at.top() < open.top(), "{last:?} {at:?}");
        assert_eq!(at.left(), closed.left());
        assert!(grown.bottom() < at.top(), "{grown:?} over the row {at:?}");
        assert!(grown.size.height < full.size.height);
        assert_eq!(bounds(cx, &fx, row.clone()), fixed, "its own row stays");
        last = at.top();
    }
    advance(cx, &fx, 40);
    assert_eq!(bounds(cx, &fx, low.clone()), open);
    assert_eq!(bounds(cx, &fx, panel.clone()), full);

    // Closing: the panel goes and the rows close up, into the plain grid.
    toggle(cx, &fx, &big);
    assert!(find(cx, &fx, panel.clone()).is_none());
    advance(cx, &fx, 60);
    let mid = bounds(cx, &fx, low.clone()).top();
    assert!(mid > closed.top() && mid < open.top(), "{mid:?}");
    // Reopened on the way: it turns back from where it is.
    toggle(cx, &fx, &big);
    assert_eq!(bounds(cx, &fx, low.clone()).top(), mid);
    advance(cx, &fx, 160);
    assert_eq!(bounds(cx, &fx, low.clone()), open);
    toggle(cx, &fx, &big);
    advance(cx, &fx, 160);
    assert_eq!(bounds(cx, &fx, low.clone()), closed);
    assert_eq!(bounds(cx, &fx, row.clone()), fixed);
    assert!(
        find(cx, &fx, "tile-panels").is_none(),
        "the plain grid again"
    );
}

/// #2508: a lower row that must scroll up to show its panel glides there,
/// and the wheel scrolls from the new offset while it does.
#[gpui_kit::test]
fn a_tiles_reveal_glides(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, many_folders);
    run(cx, &fx, CommandId::ViewTiles);
    let list = bounds(cx, &fx, "pane-1");
    let target = (0..80)
        .map(|i| d(&fx, i))
        .filter(|p| find(cx, &fx, id("entry", p)).is_some_and(|b| b.bottom() < list.bottom()))
        .last()
        .expect("a folder in the last whole row");
    let tile = id("entry", &target);
    let before = bounds(cx, &fx, tile.clone()).top();
    toggle(cx, &fx, &target);
    let after = bounds(cx, &fx, tile.clone()).top();
    assert!(after < before - px(20.), "revealed: {before:?} {after:?}");
    toggle(cx, &fx, &target);
    let start = bounds(cx, &fx, tile.clone()).top();
    motion(cx, true);
    toggle(cx, &fx, &target);
    assert_eq!(bounds(cx, &fx, tile.clone()).top(), start, "no jump");
    advance(cx, &fx, 160);
    let panel = bounds(cx, &fx, id("tile-panel", &target));
    let grid = bounds(cx, &fx, "tile-panels");
    assert!(panel.bottom() <= grid.bottom(), "{panel:?} {grid:?}");
}

/// A folder left while its rows still close up over a panel: the next one,
/// as many rows long, is drawn in its place from its first frame.
#[gpui_kit::test]
fn a_glide_stays_with_the_folder_it_ran_in(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |root| {
        many_folders(root);
        // The root's own count, this folder included.
        for i in 0..86 {
            fs::create_dir_all(root.join(format!("twin/t{i:02}"))).unwrap();
        }
    });
    run(cx, &fx, CommandId::ViewTiles);
    let (big, twin) = (fx.root.join("big"), fx.root.join("twin"));
    toggle(cx, &fx, &big);
    motion(cx, true);
    toggle(cx, &fx, &big);
    advance(cx, &fx, 20);
    let path = s(&twin);
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane()
            .update(cx, |p, cx| p.navigate_exact(&path, cx))
    });
    settle(cx, &fx);
    let low = id("entry", &twin.join("t20"));
    let first = bounds(cx, &fx, low.clone());
    advance(cx, &fx, 200);
    assert_eq!(first, bounds(cx, &fx, low));
}

/// DEVSYNC-4: a panel's tiles draw a file link with its target's icon
/// (`pagelink` has no extension of its own and nothing else in the panel is
/// HTML).
#[cfg(unix)]
#[gpui_kit::test]
fn a_tiles_panel_draws_a_file_link_with_its_targets_icon(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |root| {
        // The only HTML in the panel is the link's target's icon.
        fs::write(root.join("page.html"), "x").unwrap();
        std::os::unix::fs::symlink(root.join("page.html"), root.join("alpha/pagelink")).unwrap();
    });
    run(cx, &fx, CommandId::ViewTiles);
    let alpha = fx.root.join("alpha");
    click(cx, &fx, id("caret", &alpha));
    let html_icons = |cx: &mut TestAppContext, within: SharedString| {
        let icon = ElementId::from(SharedString::from("icon-html"));
        cx.update_window(fx.handle, move |_, w, _| {
            let within = ElementId::from(within);
            gpui_kit::base::test_support::snapshots(w)
                .iter()
                .filter(|e| e.path().contains(&within) && e.path().last() == Some(&icon))
                .count()
        })
        .unwrap()
    };
    assert_eq!(
        html_icons(cx, id("tile-panel", &alpha)),
        1,
        "the link wears the page's icon"
    );
}

/// `folder-peek-tiles.spec.ts` "interrupted toggles leave no ghost, faded
/// panel or hidden tile": after toggles at random short intervals the drawn
/// panels are the open set, and no panel is over the grid row.
#[gpui_kit::test]
fn rapid_tiles_toggles_draw_the_open_set(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewTiles);
    motion(cx, true);
    let folders = ["alpha", "beta", "big"].map(|n| fx.root.join(n));
    let mut seed: u64 = 11;
    let mut random = || {
        seed = seed * 48271 % 2147483647;
        seed as f64 / 2147483647.0
    };
    for _ in 0..30 {
        let path = &folders[(random() * 3.0) as usize % 3];
        toggle(cx, &fx, path);
        advance(cx, &fx, (random() * 120.0) as u64);
    }
    advance(cx, &fx, 160);
    let tiles: Vec<Bounds<Pixels>> = ["alpha", "beta", "big", "notes.txt", "zeta.md"]
        .iter()
        .map(|n| bounds(cx, &fx, id("entry", &fx.root.join(n))))
        .collect();
    for f in &folders {
        let open = pane(cx, &fx, |st| st.is_expanded(&s(f)));
        let drawn = find(cx, &fx, id("tile-panel", f));
        assert_eq!(drawn.is_some(), open, "{f:?}");
        if let Some(p) = drawn {
            for t in &tiles {
                assert!(
                    p.bottom() <= t.top() + px(1.) || p.top() >= t.bottom() - px(1.),
                    "{f:?} {p:?} over the row {t:?}"
                );
            }
        }
    }
}

/// A spring-loaded panel (#1242) opens with its tile staying under the
/// pointer, and goes when the drag ends.
#[gpui_kit::test]
fn a_tiles_spring_panel_opens_under_the_pointer_and_goes_with_the_drag(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewTiles);
    motion(cx, true);
    let big = fx.root.join("big");
    let tile = id("entry", &big);
    let before = bounds(cx, &fx, tile.clone());
    let from = centre(cx, &fx, id("entry", &fx.root.join("notes.txt")));
    hold_drag(cx, &fx, from, before.center());
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&big)]);
    let panel = id("tile-panel", &big);
    assert_eq!(bounds(cx, &fx, tile.clone()), before, "under the pointer");
    advance(cx, &fx, 240);
    let opened = bounds(cx, &fx, panel.clone());
    assert!(opened.size.height > px(50.), "{opened:?}");
    assert_eq!(bounds(cx, &fx, tile.clone()), before, "under the pointer");
    release(cx, &fx, point(px(5.), px(5.)));
    settle(cx, &fx);
    assert!(spring_open(cx, &fx).is_empty());
    assert!(find(cx, &fx, panel).is_none());
}

/// Scrolls the Tiles panel layout by `dy` pixels (down when positive).
fn scroll_tiles(cx: &mut TestAppContext, fx: &Fixture, dy: f32) {
    let grid = bounds(cx, fx, "tile-panels");
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_event(gpui_kit::ScrollEvent {
        position: point(grid.left() + px(4.), grid.center().y),
        delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-dy))),
        modifiers: Modifiers::default(),
        touch_phase: gpui_kit::TouchPhase::Moved,
        source: Default::default(),
    });
    settle(cx, fx);
}

/// The first two folders of grid row `row`, the first opened (its panel
/// below), scrolled so the second's tile sits `at` px below the grid's
/// top: opening the second puts its panel above the row.
fn above_band_setup(
    cx: &mut TestAppContext,
    fx: &Fixture,
    row: usize,
    at: f32,
) -> (PathBuf, PathBuf) {
    run(cx, fx, CommandId::ViewTiles);
    // Name order: alpha, beta, big, then d00…: d(i) is tile i + 3.
    let first = bounds(cx, fx, id("entry", &fx.root.join("alpha")));
    let columns = (0..20)
        .take_while(|&i| {
            find(cx, fx, id("entry", &d(fx, i))).is_some_and(|b| b.top() == first.top())
        })
        .count()
        + 3;
    let (a, b) = (d(fx, row * columns - 3), d(fx, row * columns - 2));
    toggle(cx, fx, &a);
    let (ta, tb) = (
        bounds(cx, fx, id("entry", &a)),
        bounds(cx, fx, id("entry", &b)),
    );
    assert!(
        ta.top() == tb.top() && ta.left() < tb.left(),
        "{ta:?} {tb:?}"
    );
    let grid = bounds(cx, fx, "tile-panels");
    scroll_tiles(cx, fx, f32::from(tb.top() - grid.top()) - at);
    let tb = bounds(cx, fx, id("entry", &b));
    assert!(near(tb.top(), grid.top() + px(at), 1.0), "{tb:?} {grid:?}");
    (a, b)
}

/// Resizes the window, for panes too short for a row and a tall panel.
fn resize(cx: &mut TestAppContext, fx: &Fixture, width: f32, height: f32) {
    let vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_resize(size(px(width), px(height)));
    settle(cx, fx);
}

/// #2508: opening or closing a folder of the first row moves no tile of
/// that row, in either direction, whatever the pane's height: the panel
/// fits under the row (nothing scrolls), and the scrollbar the panel may
/// bring takes no width from the columns. Lower rows only move down.
#[gpui_kit::test]
fn a_first_row_peek_moves_no_tile_of_its_row_and_no_column(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |root| {
        for i in 0..60 {
            fs::write(root.join(format!("big/g{i:02}.txt")), "").unwrap();
        }
        for i in 0..14 {
            fs::write(root.join(format!("p{i:02}.txt")), "").unwrap();
        }
    });
    run(cx, &fx, CommandId::ViewTiles);
    let row = ["alpha", "beta", "big"].map(|n| id("entry", &fx.root.join(n)));
    let below = id("entry", &fx.root.join("zeta.md"));
    let mut overflowed = 0;
    for height in [430., 500., 560., 640., 800.] {
        resize(cx, &fx, 1200., height);
        let at = |cx: &mut TestAppContext| row.clone().map(|i| bounds(cx, &fx, i));
        let before = at(cx);
        let low = bounds(cx, &fx, below.clone());
        assert!(low.top() > before[0].bottom(), "{height}: a lower row");
        // The tall panel first, then a short one that fits as it is: no
        // offset of the first may carry over.
        for name in ["big", "alpha", "big"] {
            let folder = fx.root.join(name);
            toggle(cx, &fx, &folder);
            assert_eq!(at(cx), before, "{height}: {name} open");
            let grid = bounds(cx, &fx, "tile-panels");
            let panel = bounds(cx, &fx, id("tile-panel", &folder));
            assert!(
                panel.bottom() <= grid.bottom(),
                "{height}: {name} shows whole: {panel:?} in {grid:?}"
            );
            if let Some(b) = find(cx, &fx, below.clone()) {
                assert_eq!(b.left(), low.left(), "{height}: {name}, a lower row");
                assert_eq!(b.size.width, low.size.width);
                overflowed += usize::from(b.bottom() > grid.bottom());
            } else {
                overflowed += 1;
            }
            toggle(cx, &fx, &folder);
            assert_eq!(at(cx), before, "{height}: {name} closed");
        }
    }
    assert!(overflowed > 0, "some panel made the grid overflow");
}

/// `folder-peek-tiles.spec.ts` "an above band keeps the clicked row fixed
/// on screen" (spec §14), opening and closing, motion on or reduced.
#[gpui_kit::test]
fn an_above_tiles_band_keeps_the_clicked_row_fixed_on_screen(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, many_folders);
    let (_, b) = above_band_setup(cx, &fx, 6, 420.0);
    let tile = id("entry", &b);
    let before = bounds(cx, &fx, tile.clone()).top();
    motion(cx, true);
    toggle(cx, &fx, &b);
    for _ in 0..4 {
        assert!(near(bounds(cx, &fx, tile.clone()).top(), before, 1.0));
        advance(cx, &fx, 40);
    }
    assert!(near(bounds(cx, &fx, tile.clone()).top(), before, 1.0));
    // It opened above its row, wholly on screen.
    let grid = bounds(cx, &fx, "tile-panels");
    let panel = bounds(cx, &fx, id("tile-panel", &b));
    assert!(panel.bottom() <= before, "above: {panel:?} {before:?}");
    assert!(panel.top() >= grid.top(), "{panel:?} {grid:?}");
    // Closing it with reduced motion keeps it too.
    motion(cx, false);
    toggle(cx, &fx, &b);
    assert!(find(cx, &fx, id("tile-panel", &b)).is_none());
    assert!(near(bounds(cx, &fx, tile).top(), before, 1.0));
}

/// `folder-peek-tiles.spec.ts` "an above band at the top of the list moves
/// its row down by the shortfall": keeping the row fixed would push the new
/// panel above the viewport, so the scroll stops with the panel's top at
/// the viewport's top; the row moves down by that shortfall only.
#[gpui_kit::test]
fn an_above_tiles_band_near_the_top_moves_its_row_down_by_the_shortfall(cx: &mut TestAppContext) {
    use explorer_gpui::domain::tile_panels::BAND_GAP;
    let fx = fixture_with(cx, many_folders);
    let (_, b) = above_band_setup(cx, &fx, 3, 30.0);
    let tile = id("entry", &b);
    let panel = id("tile-panel", &b);
    let before = bounds(cx, &fx, tile.clone()).top();
    motion(cx, true);
    toggle(cx, &fx, &b);
    advance(cx, &fx, 160);
    let grid = bounds(cx, &fx, "tile-panels");
    let row = bounds(cx, &fx, tile.clone()).top();
    let p = bounds(cx, &fx, panel.clone());
    // The panel's top is at the viewport's top (the grid's 8px padding,
    // `TilePanelsView.svelte:191` `viewportPadding="8px"`)…
    assert!(near(p.top(), grid.top() + px(8.), 1.0), "{p:?} {grid:?}");
    // …and the row sits right below it: it moved down by the shortfall.
    assert!(near(row, p.bottom() + px(BAND_GAP), 1.0), "{row:?} {p:?}");
    assert!(
        row > before + px(20.),
        "it moved down: {before:?} -> {row:?}"
    );
}

/// Review round 1, finding 1 (`tile-panel-outline.ts` `groupOutlines`): a
/// temporary panel's bridge is its tab's own column between the row and
/// the panel, nothing more. Inside it the peek holds and drops land in the
/// folder; beside the tab in the band gap, or below the panel, the drop
/// lands in the listed folder.
#[gpui_kit::test]
fn a_tiles_spring_bridge_is_only_the_tab_column_between_row_and_panel(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewTiles);
    let alpha = fx.root.join("alpha");
    let zeta = fx.root.join("zeta.md");
    let spring = |cx: &mut TestAppContext| {
        let from = centre(cx, &fx, id("entry", &zeta));
        let over = centre(cx, &fx, id("entry", &alpha));
        hold_drag(cx, &fx, from, over);
        advance(cx, &fx, 650);
        assert_eq!(spring_open(cx, &fx), [s(&alpha)]);
        let tile = bounds(cx, &fx, id("entry", &alpha));
        let panel = bounds(cx, &fx, id("tile-panel", &alpha));
        assert!(panel.top() > tile.bottom() + px(4.), "{tile:?} {panel:?}");
        (tile, panel)
    };
    let missed = |cx: &mut TestAppContext, at: Point<Pixels>, what: &str| {
        release(cx, &fx, at);
        settle(cx, &fx);
        assert!(zeta.is_file(), "{what}: stays in the listed folder");
        assert!(!alpha.join("zeta.md").exists(), "{what}: not in alpha");
        assert!(
            spring_open(cx, &fx).is_empty(),
            "{what}: the drop closes it"
        );
    };
    // Inside the bridge, to its edges: the peek holds.
    let (tile, panel) = spring(cx);
    let gap = (tile.bottom() + panel.top()) / 2.;
    for at in [
        point(tile.left() + px(2.), gap),
        point(tile.right() - px(2.), gap),
        point(tile.center().x, tile.bottom() + px(1.)),
        point(tile.center().x, panel.top() - px(1.)),
    ] {
        held_move(cx, &fx, at);
        assert_eq!(spring_open(cx, &fx), [s(&alpha)], "inside at {at:?}");
    }
    // Just beside the tab's column in the band gap: not the peek's.
    missed(cx, point(tile.right() + px(6.), gap), "beside the tab");
    let (tile, _) = spring(cx);
    missed(cx, point(tile.left() - px(6.), gap), "left of the tab");
    // Below the panel: not the peek's.
    let (_, panel) = spring(cx);
    missed(
        cx,
        point(panel.center().x, panel.bottom() + px(6.)),
        "below the panel",
    );
    // Inside: the drop lands in the folder.
    let (tile, panel) = spring(cx);
    let at = point(tile.right() - px(2.), (tile.bottom() + panel.top()) / 2.);
    release(cx, &fx, at);
    settle(cx, &fx);
    assert!(
        alpha.join("zeta.md").is_file(),
        "the bridge drops into alpha"
    );
}

/// Review round 1, finding 2 (`use-native-drop-target.svelte.ts`
/// `peekRowDropTarget`): a row inset's gutter drops where the row's peek
/// says only while it is a peek row: into a spring folder while springs are
/// open, else into a permanent peek's folder below the top level; a
/// top-level row's gutter, or any with Folder Peek off, is the pane
/// background (the listed folder).
#[gpui_kit::test]
fn a_row_insets_gutter_drops_into_a_folder_only_inside_a_peek(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |root| fs::write(root.join("loose.txt"), "l").unwrap());
    inset_rows(cx, &fx);
    run(cx, &fx, CommandId::ViewDetails);
    let (alpha, beta) = (fx.root.join("alpha"), fx.root.join("beta"));
    let gutter = |cx: &mut TestAppContext, row: &Path| {
        let b = bounds(cx, &fx, id("entry", row));
        point(b.left() - px(1.5), b.center().y)
    };
    // Drags `name` onto `big` and, before it springs, releases at `row`'s
    // gutter.
    let drop_at = |cx: &mut TestAppContext, name: &str, row: &Path| {
        let from = centre(cx, &fx, id("entry", &fx.root.join(name)));
        let rest = centre(cx, &fx, id("entry", &fx.root.join("big")));
        hold_drag(cx, &fx, from, rest);
        let at = gutter(cx, row);
        release(cx, &fx, at);
        settle(cx, &fx);
        assert!(spring_open(cx, &fx).is_empty());
    };
    // A top-level folder's gutter with no spring open: the listed folder.
    drop_at(cx, "zeta.md", &beta);
    assert!(fx.root.join("zeta.md").is_file() && !beta.join("zeta.md").exists());
    // Below the top level in a user's peek: the row's peek folder.
    toggle(cx, &fx, &alpha);
    let inner = alpha.join("inner");
    drop_at(cx, "zeta.md", &inner);
    assert!(
        inner.join("zeta.md").is_file(),
        "a peeked folder row's gutter"
    );
    let one = alpha.join("one.txt");
    drop_at(cx, "notes.txt", &one);
    assert!(
        alpha.join("notes.txt").is_file(),
        "a peeked file row's gutter"
    );
    // Folder Peek off: every gutter is the listed folder's.
    settings(cx, &fx, |s| s.folder_peek = false);
    drop_at(cx, "loose.txt", &beta);
    assert!(fx.root.join("loose.txt").is_file() && !beta.join("loose.txt").exists());
}

fn listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

/// Review round 1, finding 3 (`folder-peek-spring-load.spec.ts` "holding
/// over a folder springs it open, Escape closes it, a release on a child
/// row moves into it"): Escape during a drag closes its springs and
/// cancels it, so the release moves nothing; the next drag works.
#[gpui_kit::test]
fn escape_cancels_a_drag_and_closes_its_springs(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let alpha = fx.root.join("alpha");
    let before = listing(&alpha);
    let from = centre(cx, &fx, id("entry", &fx.root.join("zeta.md")));
    let over = centre(cx, &fx, id("entry", &alpha));
    hold_drag(cx, &fx, from, over);
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&alpha)]);
    keys(cx, &fx, "escape");
    assert!(spring_open(cx, &fx).is_empty(), "Escape closes the springs");
    assert!(
        !cx.update(|cx| cx.has_active_drag()),
        "and cancels the drag"
    );
    held_move(cx, &fx, over);
    advance(cx, &fx, 650);
    assert!(
        spring_open(cx, &fx).is_empty(),
        "a cancelled drag springs nothing"
    );
    release(cx, &fx, over);
    settle(cx, &fx);
    assert_eq!(listing(&alpha), before, "the release moves nothing");
    assert!(fx.root.join("zeta.md").is_file());
    // The next drag springs and drops as usual.
    hold_drag(cx, &fx, from, over);
    advance(cx, &fx, 650);
    let one = centre(cx, &fx, id("entry", &alpha.join("one.txt")));
    held_move(cx, &fx, one);
    release(cx, &fx, one);
    settle(cx, &fx);
    assert!(alpha.join("zeta.md").is_file(), "then a drop lands");
}

/// #1269: a pane hidden while its drag ended (its tab left by keyboard)
/// still holds that drag's peek when a later drag brings it back; the later
/// drag's first move elsewhere closes it, and its own hover springs as usual.
#[gpui_kit::test]
fn a_peek_left_open_in_a_hidden_tab_closes_under_the_next_drag(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::NewTab);
    run(cx, &fx, CommandId::ViewDetails);
    run(cx, &fx, CommandId::NextTab);
    run(cx, &fx, CommandId::ViewDetails);
    let (alpha, beta) = (fx.root.join("alpha"), fx.root.join("beta"));
    let from = centre(cx, &fx, id("entry", &fx.root.join("zeta.md")));
    let over = centre(cx, &fx, id("entry", &alpha));
    hold_drag(cx, &fx, from, over);
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&alpha)]);
    run(cx, &fx, CommandId::NextTab);
    assert!(spring_open(cx, &fx).is_empty(), "the other tab's pane");
    release(cx, &fx, point(px(5.), px(5.)));
    settle(cx, &fx);

    let from = centre(cx, &fx, id("entry", &fx.root.join("notes.txt")));
    let over = centre(cx, &fx, id("entry", &beta));
    hold_drag(cx, &fx, from, over);
    run(cx, &fx, CommandId::NextTab);
    let over = centre(cx, &fx, id("entry", &beta));
    held_move(cx, &fx, over);
    settle(cx, &fx);
    assert!(spring_open(cx, &fx).is_empty(), "the old peek closed");
    let over = centre(cx, &fx, id("entry", &beta));
    held_move(cx, &fx, over);
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&beta)], "and beta springs");
    release(cx, &fx, over);
    settle(cx, &fx);
    assert!(spring_open(cx, &fx).is_empty());
    assert!(beta.join("notes.txt").is_file(), "the drop lands in beta");
}

/// Review round 1, finding 3 (spec "a source deleted elsewhere mid-drag
/// cancels the drag instead of attempting a move"): when the pane's
/// refresh drops a dragged row because its file is gone, the drag ends and
/// the release moves nothing, with no error.
#[gpui_kit::test]
fn a_source_deleted_mid_drag_cancels_the_drag(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let toasts = record_toasts(cx, &fx);
    let alpha = fx.root.join("alpha");
    let before = listing(&alpha);
    let zeta = fx.root.join("zeta.md");
    let from = centre(cx, &fx, id("entry", &zeta));
    let over = centre(cx, &fx, id("entry", &alpha));
    hold_drag(cx, &fx, from, over);
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&alpha)]);
    fs::remove_file(&zeta).unwrap();
    fx.watcher.changed(&fx.root);
    advance(cx, &fx, 400);
    assert!(
        find(cx, &fx, id("entry", &zeta)).is_none(),
        "the refresh dropped it"
    );
    assert!(spring_open(cx, &fx).is_empty(), "no spring");
    assert!(!cx.update(|cx| cx.has_active_drag()), "the drag ended");
    let over = centre(cx, &fx, id("entry", &alpha));
    held_move(cx, &fx, over);
    release(cx, &fx, over);
    settle(cx, &fx);
    assert_eq!(listing(&alpha), before, "the release moves nothing");
    assert!(
        toasts.borrow().is_empty(),
        "no error: {:?}",
        toasts.borrow()
    );
}

/// FP review round 2, finding 2a (`use-pointer-drag.svelte.ts`
/// `sourceGone`, whose `entryMeta` holds peek rows too): a source inside an
/// open peek that is deleted mid-drag cancels the drag, and the release
/// moves nothing.
#[gpui_kit::test]
fn a_source_inside_an_open_peek_deleted_mid_drag_cancels_the_drag(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let toasts = record_toasts(cx, &fx);
    let alpha = fx.root.join("alpha");
    let beta = fx.root.join("beta");
    click(cx, &fx, id("caret", &alpha));
    let one = alpha.join("one.txt");
    let from = centre(cx, &fx, id("entry", &one));
    let over = centre(cx, &fx, id("entry", &beta));
    hold_drag(cx, &fx, from, over);
    advance(cx, &fx, 650);
    assert_eq!(spring_open(cx, &fx), [s(&beta)]);
    fs::remove_file(&one).unwrap();
    fx.watcher.changed(&alpha);
    advance(cx, &fx, 400);
    assert!(
        find(cx, &fx, id("entry", &one)).is_none(),
        "the peek's refresh dropped it"
    );
    assert!(!cx.update(|cx| cx.has_active_drag()), "the drag ended");
    assert!(spring_open(cx, &fx).is_empty(), "no spring");
    let over = centre(cx, &fx, id("entry", &beta));
    held_move(cx, &fx, over);
    release(cx, &fx, over);
    settle(cx, &fx);
    assert!(listing(&beta).is_empty(), "the release moves nothing");
    assert!(
        toasts.borrow().is_empty(),
        "no error: {:?}",
        toasts.borrow()
    );
}

/// FP review round 2, finding 2b (`sourceGone`: "its pane navigated"): the
/// source pane navigating to a folder that does not list the source cancels
/// the drag; a release there moves nothing.
#[gpui_kit::test]
fn the_source_pane_navigating_away_cancels_the_drag(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let alpha = fx.root.join("alpha");
    let inner = alpha.join("inner");
    let zeta = fx.root.join("zeta.md");
    let from = centre(cx, &fx, id("entry", &zeta));
    let over = centre(cx, &fx, id("entry", &fx.root.join("beta")));
    hold_drag(cx, &fx, from, over);
    assert!(cx.update(|cx| cx.has_active_drag()), "dragging");
    cx.dispatch_action(
        fx.handle,
        explorer_gpui::ui::workspace::NavigateTo(s(&alpha)),
    );
    advance(cx, &fx, 100);
    assert_eq!(pane(cx, &fx, |p| p.path().to_string()), s(&alpha));
    assert!(!cx.update(|cx| cx.has_active_drag()), "the drag ended");
    let before = listing(&inner);
    let over = centre(cx, &fx, id("entry", &inner));
    held_move(cx, &fx, over);
    release(cx, &fx, over);
    settle(cx, &fx);
    assert_eq!(listing(&inner), before, "nothing moved into alpha/inner");
    assert!(zeta.exists(), "zeta.md stayed where it was");
}

/// Review round 1, finding 6, on the path that still reaches it after
/// round 2: a navigation that keeps the source listed (here inside a
/// permanent peek of the folder left) does not cancel the drag, and it
/// voids a running delay (the pane's `spring_epoch`, the WebView driver's
/// reset when a pane replaces its spring request). Away and back mid-delay,
/// then onto the same folder again: it springs a full 600ms after the new
/// hover, not when the old delay would have ended.
#[gpui_kit::test]
fn a_navigation_that_keeps_the_source_listed_restarts_the_spring_delay(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let alpha = fx.root.join("alpha");
    let inner = alpha.join("inner");
    click(cx, &fx, id("caret", &alpha));
    cx.dispatch_action(
        fx.handle,
        explorer_gpui::ui::workspace::NavigateTo(s(&alpha)),
    );
    settle(cx, &fx);
    let from = centre(cx, &fx, id("entry", &alpha.join("one.txt")));
    let over = centre(cx, &fx, id("entry", &inner));
    hold_drag(cx, &fx, from, over);
    advance(cx, &fx, 300);
    run(cx, &fx, CommandId::GoUp);
    assert_eq!(pane(cx, &fx, |p| p.path().to_string()), s(&fx.root), "up");
    assert!(
        find(cx, &fx, id("entry", &alpha.join("one.txt"))).is_some(),
        "the source is listed in alpha's peek"
    );
    run(cx, &fx, CommandId::GoBack);
    assert_eq!(pane(cx, &fx, |p| p.path().to_string()), s(&alpha), "back");
    assert!(
        cx.update(|cx| cx.has_active_drag()),
        "the source stayed listed, so the drag goes on"
    );
    let over = centre(cx, &fx, id("entry", &inner));
    held_move(cx, &fx, over);
    advance(cx, &fx, 400);
    assert!(
        spring_open(cx, &fx).is_empty(),
        "the old delay (due 300ms after the first hover's 600) does not fire"
    );
    advance(cx, &fx, 250);
    assert_eq!(
        spring_open(cx, &fx),
        [s(&inner)],
        "600ms after the new hover"
    );
    release(cx, &fx, point(px(5.), px(5.)));
    settle(cx, &fx);
}

/// A peek folder's watch registers on the blocking pool, never the UI
/// thread (PV-a2-W1): while it hangs the peek still opens, and lists once
/// watched (SUB-2, the WebView's `pane-peek-watch` reads after
/// `owner.update`), a registration for a peek closed meanwhile is dropped
/// when it lands, and reopening it watches it.
#[gpui_kit::test]
fn a_hung_peek_watch_registration_leaves_the_window_working(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |root| {
        fs::create_dir(root.join("slow")).unwrap();
        fs::write(root.join("slow/inner.txt"), "").unwrap();
    });
    run(cx, &fx, CommandId::ViewDetails);
    let slow = fx.root.join("slow");
    fx.watcher.stall(&slow);
    toggle(cx, &fx, &slow);
    assert!(
        !rows(cx, &fx).contains(&"slow/inner.txt".to_string()),
        "the peek is read once its watch registered: {:?}",
        rows(cx, &fx)
    );
    assert_eq!(fx.watcher.changed(&slow), 0, "not registered yet");
    toggle(cx, &fx, &slow);
    fx.watcher.release(&slow);
    advance(cx, &fx, 500);
    assert_eq!(
        fx.watcher.live(&slow),
        0,
        "the late registration is dropped"
    );
    toggle(cx, &fx, &slow);
    assert_eq!(fx.watcher.live(&slow), 1, "reopened, it is watched");
}

/// Watch-before-list (SUB-2): a peek reads its folder once its watch
/// registered, so a file made while it registers shows.
#[gpui_kit::test]
fn a_file_made_while_a_peeks_watch_registers_shows(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |root| {
        fs::create_dir(root.join("slow")).unwrap();
        fs::write(root.join("slow/inner.txt"), "").unwrap();
    });
    run(cx, &fx, CommandId::ViewDetails);
    let slow = fx.root.join("slow");
    fx.watcher.stall(&slow);
    toggle(cx, &fx, &slow);
    assert!(!rows(cx, &fx).contains(&"slow/inner.txt".to_string()));
    fs::write(slow.join("zz-new.txt"), "").unwrap();
    fx.watcher.release(&slow);
    advance(cx, &fx, 500);
    advance(cx, &fx, 500);
    assert!(
        rows(cx, &fx).contains(&"slow/zz-new.txt".to_string()),
        "{:?}",
        rows(cx, &fx)
    );
}

/// A peek whose watch the platform refused asks for it again at the next
/// peek update, instead of keeping a watch that hears nothing (PV-a2-W1).
#[gpui_kit::test]
fn a_refused_peek_watch_is_tried_again(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |root| {
        fs::create_dir(root.join("slow")).unwrap();
        fs::write(root.join("slow/inner.txt"), "").unwrap();
        fs::create_dir(root.join("other")).unwrap();
        fs::write(root.join("other/x.txt"), "").unwrap();
    });
    run(cx, &fx, CommandId::ViewDetails);
    let slow = fx.root.join("slow");
    fx.watcher.refuse(&slow, true);
    toggle(cx, &fx, &slow);
    advance(cx, &fx, 500);
    assert_eq!(fx.watcher.live(&slow), 0);
    fx.watcher.refuse(&slow, false);
    toggle(cx, &fx, &fx.root.join("other"));
    advance(cx, &fx, 500);
    assert_eq!(fx.watcher.live(&slow), 1, "the next update registered it");
}

/// L:1323 (`docs/lessons/1323-permanent-peek-drop.md`): a file row inside
/// an open peek takes a drop into the peek's folder, in Details, List and
/// Tiles, instead of passing it to the pane (which would leave the dropped
/// file where it was).
#[gpui_kit::test]
fn a_drop_on_a_file_inside_a_peek_lands_in_the_peeks_folder(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |root| {
        for name in ["d.txt", "l.txt", "t.txt"] {
            fs::write(root.join(name), name).unwrap();
        }
    });
    let alpha = fx.root.join("alpha");
    for (view, name) in [
        (CommandId::ViewDetails, "d.txt"),
        (CommandId::ViewList, "l.txt"),
        (CommandId::ViewTiles, "t.txt"),
    ] {
        run(cx, &fx, view);
        if find(cx, &fx, id("entry", &alpha.join("one.txt"))).is_none() {
            if view == CommandId::ViewTiles {
                click(cx, &fx, id("entry", &alpha));
                run(cx, &fx, CommandId::PeekFolder);
            } else {
                click(cx, &fx, id("caret", &alpha));
            }
        }
        let from = id("entry", &fx.root.join(name));
        let onto = id("entry", &alpha.join("one.txt"));
        cx.update_window(fx.handle, |_, w, cx| w.drag_to(from, onto, cx))
            .unwrap();
        settle(cx, &fx);
        assert!(
            alpha.join(name).is_file(),
            "{view:?}: {name} moved into alpha"
        );
        assert!(!fx.root.join(name).exists(), "{view:?}");
    }
}

/// #1902: a drag started on a file inside a peeked folder moves that file,
/// in Details, List and Tiles.
#[gpui_kit::test]
fn a_drag_starts_inside_a_peeked_folder_in_every_view(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let (alpha, beta) = (fx.root.join("alpha"), fx.root.join("beta"));
    for (view, name) in [
        (CommandId::ViewDetails, "d.txt"),
        (CommandId::ViewList, "l.txt"),
        (CommandId::ViewTiles, "t.txt"),
    ] {
        fs::write(alpha.join(name), name).unwrap();
        run(cx, &fx, view);
        toggle(cx, &fx, &alpha);
        let from = id("entry", &alpha.join(name));
        let onto = id("entry", &beta);
        cx.update_window(fx.handle, |_, w, cx| w.drag_to(from, onto, cx))
            .unwrap();
        settle(cx, &fx);
        assert!(beta.join(name).is_file(), "{view:?}: {name} moved to beta");
        assert!(!alpha.join(name).exists(), "{view:?}");
        toggle(cx, &fx, &alpha);
    }
}

/// L:1330 (`docs/lessons/1330-list-peek-lineage.md`): a List card draws the
/// open folder's own guide under its caret as well as a nested folder's
/// guide under the nested caret, as Details does.
#[gpui_kit::test]
fn a_list_card_draws_its_folders_guide_and_the_nested_one(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewList);
    let alpha = fx.root.join("alpha");
    click(cx, &fx, id("caret", &alpha));
    click(cx, &fx, id("caret", &alpha.join("inner")));
    assert!(find(cx, &fx, id("entry", &alpha.join("inner/deep.txt"))).is_some());
    let card = bounds(cx, &fx, id("list-card", &alpha));
    let (quads, scale) = cx
        .update_window(fx.handle, |_, w, _| (w.painted_quads(), w.scale_factor()))
        .unwrap();
    // Guides: 1.5px-wide filled lines (snapped to whole device pixels)
    // inside the card.
    let guides: Vec<f32> = quads
        .iter()
        .filter(|q| !q.background.is_transparent())
        .filter(|q| q.bounds.size.width.0 / scale <= 2.5)
        .map(|q| {
            let b = q.bounds;
            (
                (b.origin.x.0 + b.size.width.0 / 2.0) / scale,
                b.origin.y.0 / scale,
            )
        })
        .filter(|(x, y)| {
            *x >= f32::from(card.left())
                && *x <= f32::from(card.right())
                && *y >= f32::from(card.top()) - 4.0
                && *y <= f32::from(card.bottom())
        })
        .map(|(x, _)| x)
        .collect();
    for folder in [alpha.clone(), alpha.join("inner")] {
        let caret = f32::from(bounds(cx, &fx, id("caret", &folder)).center().x);
        assert!(
            guides.iter().any(|x| (x - caret).abs() <= 2.0),
            "a guide under {}'s caret at {caret}: {guides:?}",
            s(&folder)
        );
    }
}

/// #2702: in Details a folder's line is centred under its caret and runs
/// unbroken beside all it holds.
#[gpui_kit::test]
fn a_details_guide_runs_unbroken_under_its_caret(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let (alpha, inner) = (fx.root.join("alpha"), fx.root.join("alpha/inner"));
    click(cx, &fx, id("caret", &alpha));
    click(cx, &fx, id("caret", &inner));
    let row = |cx: &mut TestAppContext, path: &Path| bounds(cx, &fx, id("entry", path));
    let deep = row(cx, &inner.join("deep.txt"));
    let caret = bounds(cx, &fx, id("caret", &alpha)).center().x;
    let (quads, scale) = cx
        .update_window(fx.handle, |_, w, _| (w.painted_quads(), w.scale_factor()))
        .unwrap();
    let mut parts: Vec<(f32, f32)> = (quads.iter())
        .filter(|q| !q.background.is_transparent())
        .map(|q| q.bounds)
        .filter(|b| b.size.width.0 / scale <= 2.0)
        .filter(|b| {
            let middle = (b.origin.x.0 + b.size.width.0 / 2.0) / scale;
            (middle - f32::from(caret)).abs() <= 0.5
        })
        .map(|b| {
            let top = b.origin.y.0 / scale;
            (top, top + b.size.height.0 / scale)
        })
        .collect();
    parts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut end, last) = (f32::from(row(cx, &inner).top()), f32::from(deep.bottom()));
    for (top, bottom) in parts {
        assert!(
            (top - end).abs() < 0.1,
            "the line goes on from {end}, not {top}"
        );
        end = bottom;
    }
    assert!(end >= last, "the line stops at {end}, before {last}");
}

/// L:1294, `1a1503a20`: a Tiles panel's tiles are the grid's own tiles,
/// as wide and as tall as the tiles of the folder around it.
#[gpui_kit::test]
fn a_tiles_panels_tiles_are_the_grids_size(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewTiles);
    let alpha = fx.root.join("alpha");
    click(cx, &fx, id("entry", &alpha));
    run(cx, &fx, CommandId::PeekFolder);
    let grid = bounds(cx, &fx, id("entry", &fx.root.join("notes.txt")));
    let panel = bounds(cx, &fx, id("entry", &alpha.join("one.txt")));
    // (A grid tile stretches 2px past `TileLayout::height` in its row; a
    // panel tile keeps that height.)
    assert!(
        near(panel.size.width, grid.size.width, 1.0)
            && near(panel.size.height, grid.size.height, 2.5),
        "panel tile {panel:?} vs grid tile {grid:?}"
    );
}

/// L:1240 (`docs/lessons/1240-folder-peek-list.md`): opening and closing a
/// List card keeps its folder's row where it was, selected and keyed: the
/// next arrow walks from it (into the card while open, past it when shut).
#[gpui_kit::test]
fn a_list_cards_header_stays_put_and_keyed_through_a_toggle(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewList);
    let alpha = fx.root.join("alpha");
    click(cx, &fx, id("entry", &alpha));
    let header = bounds(cx, &fx, id("entry", &alpha));
    run(cx, &fx, CommandId::PeekFolder);
    assert!(find(cx, &fx, id("list-card", &alpha)).is_some(), "open");
    assert_eq!(bounds(cx, &fx, id("entry", &alpha)), header);
    assert_eq!(cursor(cx, &fx).as_deref(), Some("alpha"));
    assert_eq!(selected(cx, &fx), ["alpha"]);
    keys(cx, &fx, "down");
    assert!(
        cursor(cx, &fx).unwrap().starts_with("alpha/"),
        "{:?}",
        cursor(cx, &fx)
    );
    keys(cx, &fx, "up");
    run(cx, &fx, CommandId::PeekFolder);
    assert!(find(cx, &fx, id("list-card", &alpha)).is_none(), "shut");
    assert_eq!(bounds(cx, &fx, id("entry", &alpha)), header);
    assert_eq!(cursor(cx, &fx).as_deref(), Some("alpha"));
    assert_eq!(selected(cx, &fx), ["alpha"]);
    keys(cx, &fx, "down");
    assert_eq!(cursor(cx, &fx).as_deref(), Some("beta"));
}

/// #2680: opening a folder by its caret after scrolling away from the cursor
/// leaves the list where the user put it.
#[gpui_kit::test]
fn a_caret_pressed_off_the_cursor_does_not_scroll_the_list(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |root| {
        for i in 0..60 {
            fs::create_dir_all(root.join(format!("m{i:02}/inner"))).unwrap();
        }
    });
    run(cx, &fx, CommandId::ViewDetails);
    let alpha = fx.root.join("alpha");
    click(cx, &fx, id("caret", &alpha));
    click(cx, &fx, id("caret", &alpha));
    keys(cx, &fx, "home");
    let at = bounds(cx, &fx, "pane-1").center();
    cx.update_window(fx.handle, |_, w, cx| {
        let wheel = gpui_kit::ScrollEvent {
            position: at,
            delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-600.))),
            ..Default::default()
        };
        w.dispatch_event(wheel.to_platform_input(), cx);
    })
    .unwrap();
    settle(cx, &fx);
    let folder = (0..60)
        .map(|i| fx.root.join(format!("m{i:02}")))
        .find(|f| {
            find(cx, &fx, id("caret", f)).is_some_and(|b| (b.center().y - at.y).abs() < px(40.))
        })
        .expect("a folder in the middle of the list");
    let before = bounds(cx, &fx, id("caret", &folder));
    click(cx, &fx, id("caret", &folder));
    assert!(pane(cx, &fx, |p| p.is_expanded(&s(&folder))), "it opened");
    assert_eq!(bounds(cx, &fx, id("caret", &folder)), before);
}

// ── The filter's results alone (#2684) ─────────────────────────────────────

const RESULTS_KEY: &str = "secondary-enter";

/// Ctrl+Enter in the filter lists its matches from every folder it reaches,
/// flat, in every view and with Folder Peek off; typing goes on narrowing
/// them. Escape brings the filtered folder back, and a second the whole one.
#[gpui_kit::test]
fn ctrl_enter_lists_only_the_matches_and_escape_steps_back(cx: &mut TestAppContext) {
    for (view, peek) in [
        (CommandId::ViewDetails, true),
        (CommandId::ViewList, true),
        (CommandId::ViewTiles, true),
        (CommandId::ViewDetails, false),
    ] {
        let fx = fixture(cx);
        settings(cx, &fx, |s| s.folder_peek = peek);
        run(cx, &fx, view);
        let whole = rows(cx, &fx);
        filter(cx, &fx, "e");
        let filtered = rows(cx, &fx);
        keys(cx, &fx, RESULTS_KEY);
        let case = format!("{view:?} peek {peek}");
        let results = rows(cx, &fx);
        for want in ["alpha/inner/deep.txt", "alpha/one.txt", "notes.txt"] {
            assert!(results.contains(&want.to_string()), "{case}: {results:?}");
        }
        assert!(
            !results.contains(&"alpha".to_string()),
            "{case}: {results:?}"
        );
        assert_eq!(selected(cx, &fx), results[..1], "{case}");
        let deep = fx.root.join("alpha/inner/deep.txt");
        assert!(find(cx, &fx, id("entry", &deep)).is_some(), "{case}");

        cx.simulate_input(fx.handle, "ep");
        settle(cx, &fx);
        assert_eq!(rows(cx, &fx), ["alpha/inner/deep.txt"], "{case}");
        keys(cx, &fx, "backspace backspace");

        keys(cx, &fx, "escape");
        assert_eq!(rows(cx, &fx), filtered, "{case}: the filter stays");
        assert!(find(cx, &fx, "filter-bar").is_some(), "{case}");
        keys(cx, &fx, "escape");
        assert_eq!(rows(cx, &fx), whole, "{case}");
        assert!(find(cx, &fx, "filter-bar").is_none(), "{case}");
    }
}

/// Details says where each result is; one in the pane's own folder needs no
/// saying. Escape from the list steps back as it does in the box.
#[gpui_kit::test]
fn a_result_in_details_shows_the_folder_it_is_in(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    filter(cx, &fx, ".txt");
    keys(cx, &fx, RESULTS_KEY);
    let inner = format!("alpha{}inner", std::path::MAIN_SEPARATOR);
    let drawn = texts(cx, &fx);
    assert!(drawn.contains(&"deep.txt".to_string()), "{drawn:?}");
    assert!(drawn.contains(&inner), "{drawn:?}");
    let folders = cx
        .update_window(fx.handle, |_, w, _| w.find_all("result-folder").len())
        .unwrap();
    let (listed, shown) = pane(cx, &fx, |st| (st.listing_counts().files, st.len()));
    assert_eq!(listed, shown, "the status bar counts the results");
    let below = rows(cx, &fx).iter().filter(|r| r.contains('/')).count();
    assert!(below > 0 && below < rows(cx, &fx).len());
    assert_eq!(folders, below);

    keys(cx, &fx, "enter");
    keys(cx, &fx, "escape");
    assert!(find(cx, &fx, "filter-bar").is_some());
    assert!(!rows(cx, &fx).contains(&"alpha/inner/deep.txt".to_string()));
    keys(cx, &fx, "escape");
    assert!(find(cx, &fx, "filter-bar").is_none());
}

/// A result that is gone leaves the list on a refresh, and a renamed file is
/// renamed where it is.
#[gpui_kit::test]
fn results_follow_the_disk_and_rename_in_their_own_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    filter(cx, &fx, "deep");
    keys(cx, &fx, RESULTS_KEY);
    assert_eq!(rows(cx, &fx), ["alpha/inner/deep.txt"]);
    keys(cx, &fx, "enter f2");
    keys(cx, &fx, "secondary-a");
    cx.simulate_input(fx.handle, "deeper.txt");
    keys(cx, &fx, "enter");
    cx.run_until_parked();
    settle(cx, &fx);
    assert!(fx.root.join("alpha/inner/deeper.txt").exists());
    assert_eq!(rows(cx, &fx), ["alpha/inner/deeper.txt"]);

    std::fs::remove_file(fx.root.join("alpha/inner/deeper.txt")).unwrap();
    run(cx, &fx, CommandId::Refresh);
    settle(cx, &fx);
    assert!(rows(cx, &fx).is_empty(), "{:?}", rows(cx, &fx));
}

/// #2696: F5 from the filter box searches again, in the plain filter and in
/// its results: what came and went since is found, in this folder and in the
/// ones inside it.
#[gpui_kit::test]
fn f5_in_the_filter_searches_again(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    filter(cx, &fx, "deep");
    assert_eq!(rows(cx, &fx), ["alpha"], "the folder a match is in");
    std::fs::write(fx.root.join("deep-here.txt"), "").unwrap();
    std::fs::write(fx.root.join("beta/deep-there.txt"), "").unwrap();
    keys(cx, &fx, "f5");
    settle(cx, &fx);
    assert_eq!(rows(cx, &fx), ["alpha", "beta", "deep-here.txt"]);

    keys(cx, &fx, RESULTS_KEY);
    std::fs::write(fx.root.join("alpha/inner/deep-new.txt"), "").unwrap();
    std::fs::remove_file(fx.root.join("deep-here.txt")).unwrap();
    keys(cx, &fx, "f5");
    settle(cx, &fx);
    let found = rows(cx, &fx);
    for name in [
        "alpha/inner/deep.txt",
        "alpha/inner/deep-new.txt",
        "beta/deep-there.txt",
    ] {
        assert!(found.iter().any(|f| f == name), "{name} in {found:?}");
    }
    assert_eq!(found.len(), 3, "{found:?}");

    // The rename box keeps F5: what is being typed there stays.
    keys(cx, &fx, "escape escape");
    keys(cx, &fx, "down f2");
    keys(cx, &fx, "secondary-a");
    cx.simulate_input(fx.handle, "ren");
    keys(cx, &fx, "f5");
    cx.simulate_input(fx.handle, "amed");
    keys(cx, &fx, "enter");
    settle(cx, &fx);
    assert!(fx.root.join("renamed").exists(), "{:?}", rows(cx, &fx));
}

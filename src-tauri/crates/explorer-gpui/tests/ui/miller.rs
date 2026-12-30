//! Headless UI tests for Miller columns (`miller-columns`,
//! `miller-columns-mutations`, `miller-resize`, `miller-to-bookmarks`, native
//! `miller-column-freshness`): real temp dirs, real views, the manual
//! watcher. Each test asserts what the user sees: which columns show, what
//! they list, where they sit, and what a click or a drop does.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::settings::Settings;
use explorer_gpui::model::pane::PaneState;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::InputEvent as _;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Pixels, Point,
    SharedString, TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    watcher: ManualWatcher,
    /// What the recording launcher was asked to open.
    opened: Arc<std::sync::Mutex<Vec<PathBuf>>>,
}

fn s(p: &Path) -> String {
    common::wire(p)
}

/// root/{a/{b/{c/{leaf.txt}, empty/}, Beta/, .hidden/, dots/{.only}, empty/,
/// file.txt}, top.txt}
fn fixture(cx: &mut TestAppContext) -> Fixture {
    fixture_with(cx, |_| {})
}

fn fixture_with(cx: &mut TestAppContext, settings: impl FnOnce(&mut Settings)) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    for d in [
        "a/b/c",
        "a/b/empty",
        "a/Beta",
        "a/.hidden",
        "a/dots",
        "a/empty",
    ] {
        fs::create_dir_all(root.join(d)).unwrap();
    }
    fs::write(root.join("a/b/c/leaf.txt"), "leaf").unwrap();
    fs::write(root.join("a/dots/.only"), "").unwrap();
    fs::write(root.join("a/file.txt"), "f").unwrap();
    fs::write(root.join("top.txt"), "t").unwrap();
    let start = s(&root.join("a/b/c"));
    let watcher = ManualWatcher::default();
    let opened = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = opened.clone();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.settings.new_tab_home = false;
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = s(&root);
        state.watcher = Rc::new(watcher.clone());
        state.launcher = Arc::new(move |p: &Path, _: Option<u32>| {
            log.lock().unwrap().push(p.to_path_buf());
            Ok(())
        });
        settings(&mut state.settings);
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
        opened,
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

fn settings(cx: &mut TestAppContext, fx: &Fixture, f: impl FnOnce(&mut Settings)) {
    cx.update(|cx| AppState::update_settings(cx, f));
    settle(cx, fx);
}

fn with_window<R>(
    cx: &mut TestAppContext,
    fx: &Fixture,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    cx.update_window(fx.handle, |_, w, cx| f(w, cx)).unwrap()
}

fn pane_state<R>(cx: &mut TestAppContext, fx: &Fixture, f: impl FnOnce(&PaneState) -> R) -> R {
    fx.ws
        .read_with(cx, |ws, cx| f(&ws.active_pane().read(cx).state))
}

fn pane_id(cx: &mut TestAppContext, fx: &Fixture) -> u64 {
    fx.ws.read_with(cx, |ws, cx| ws.active_pane().read(cx).id)
}

fn navigate(cx: &mut TestAppContext, fx: &Fixture, path: &Path) {
    let path = s(path);
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |p, cx| p.navigate(&path, cx))
    });
    settle(cx, fx);
}

fn find(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> Option<Bounds<Pixels>> {
    let id = id.into();
    cx.update_window(fx.handle, move |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

fn id(text: String) -> SharedString {
    SharedString::from(text)
}

fn panel(cx: &mut TestAppContext, fx: &Fixture, pane: u64) -> Option<Bounds<Pixels>> {
    find(cx, fx, id(format!("miller-{pane}")))
}

fn column(cx: &mut TestAppContext, fx: &Fixture, pane: u64, i: usize) -> Option<Bounds<Pixels>> {
    find(cx, fx, id(format!("miller-col-{pane}-{i}")))
}

fn entry_id(path: &Path) -> SharedString {
    id(format!("miller-entry-{}", s(path)))
}

fn list_entry_id(path: &Path) -> SharedString {
    id(format!("entry-{}", s(path)))
}

/// The texts drawn inside `bounds`, top to bottom.
fn texts_in(cx: &mut TestAppContext, fx: &Fixture, bounds: Bounds<Pixels>) -> Vec<String> {
    let mut found: Vec<(Pixels, String)> = with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| bounds.contains(&t.bounds().center()))
            .map(|t| (t.bounds().origin.y, t.text().to_string()))
            .collect()
    });
    found.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    // `distinct_text::name` attaches test_text on both its outer sizing box
    // and its inner fitted text at the same y when `diff_at > 0`.
    found.dedup_by(|a, b| (f32::from(a.0) - f32::from(b.0)).abs() < 1.0 && a.1 == b.1);
    found.into_iter().map(|(_, t)| t).collect()
}

/// What column `i` shows: its header, then its folders.
fn column_texts(cx: &mut TestAppContext, fx: &Fixture, i: usize) -> Vec<String> {
    let pane = pane_id(cx, fx);
    let bounds = column(cx, fx, pane, i).expect("column");
    texts_in(cx, fx, bounds)
}

fn near(a: Pixels, b: Pixels, tolerance: f32) -> bool {
    (f32::from(a) - f32::from(b)).abs() <= tolerance
}

/// Toggling shows the nearest ancestors as columns left of the list: the
/// root is never one, each lists its folders by name without hidden ones,
/// the columns share the panel and span its height, and the entries span
/// their column (`miller-columns.spec` "appear", "header contiguous").
#[gpui_kit::test]
fn toggling_shows_the_ancestor_columns_left_of_the_list(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let pane = pane_id(cx, &fx);
    assert!(panel(cx, &fx, pane).is_none(), "off by default");

    run(cx, &fx, CommandId::ToggleMillerColumns);
    let p = panel(cx, &fx, pane).expect("the panel shows");
    let list = find(cx, &fx, id(format!("pane-{pane}"))).unwrap();
    assert!(
        p.right() <= list.left() + px(1.),
        "left of the list: {p:?} {list:?}"
    );
    assert!(near(p.size.width, px(200.), 1.), "default width: {p:?}");
    assert!(near(p.size.height, list.size.height, 1.), "full height");
    // The preferred count (2): a lists b, b lists c.
    assert_eq!(
        column_texts(cx, &fx, 0),
        ["A", "b", "Beta", "dots", "empty"],
        "folders only, by name, no hidden ones"
    );
    assert_eq!(column_texts(cx, &fx, 1), ["B", "c", "empty"]);
    assert!(column(cx, &fx, pane, 2).is_none());
    let (c0, c1) = (
        column(cx, &fx, pane, 0).unwrap(),
        column(cx, &fx, pane, 1).unwrap(),
    );
    assert!(near(c0.left(), p.left(), 1.) && near(c1.right(), p.right(), 1.));
    assert!(near(c0.right(), c1.left(), 1.), "contiguous");
    assert!(near(c0.size.width, c1.size.width, 1.), "equal shares");
    assert!(near(c0.size.height, p.size.height, 1.));
    let b = find(cx, &fx, entry_id(&fx.root.join("a/b"))).unwrap();
    let header = find(cx, &fx, id(format!("miller-header-{pane}-0"))).unwrap();
    assert!(
        near(b.top(), header.bottom(), 1.),
        "the header sits on the first entry (#89): {header:?} {b:?}"
    );
    assert!(near(header.top(), c0.top(), 1.));
    assert!(
        near(b.left(), c0.left() + px(4.), 1.5) && near(b.right(), c0.right() - px(4.), 1.5),
        "entries span the column inside its padding: {b:?} in {c0:?}"
    );

    run(cx, &fx, CommandId::ToggleMillerColumns);
    assert!(panel(cx, &fx, pane).is_none(), "toggled off");
    run(cx, &fx, CommandId::MillerLayers3);
    assert_eq!(
        column_texts(cx, &fx, 0)[0],
        s(&fx.root)
            .rsplit(['/', '\\'])
            .next()
            .unwrap()
            .to_uppercase()
    );
    navigate(cx, &fx, &fx.root);
    let top = fx.root.parent().unwrap();
    assert_eq!(
        pane_state(cx, &fx, |st| st.miller),
        Some(3),
        "the choice survives navigation"
    );
    if top != Path::new("/") {
        assert!(panel(cx, &fx, pane).is_some());
    }
}

/// A:026 (#89, `.col-header` has no `background` or `border-bottom`) and
/// A:106 (Miller entries take the file list's spacing: 13px type, 8px gap,
/// 8px side padding, 1px between rows): a column's header paints what the
/// column's body paints, with no fill and no rule on its bottom edge, so it
/// flows into the folders under it; each entry's name starts 33px in (1px
/// border, 8px padding, the 16px icon, the 8px gap) and rows sit 1px apart.
#[gpui_kit::test]
fn miller_headers_flow_into_their_entries_at_the_file_lists_spacing(cx: &mut TestAppContext) {
    use common::paint::{f32_bounds, painted_quads, top_paint};
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ToggleMillerColumns);
    let pane = pane_id(cx, &fx);
    let c0 = column(cx, &fx, pane, 0).unwrap();
    let header = find(cx, &fx, id(format!("miller-header-{pane}-0"))).unwrap();
    let (quads, scale) = painted_quads(cx, fx.handle);
    let (h, c) = (f32_bounds(header), f32_bounds(c0));
    // What the column's own body paints, in the padding strip beside the
    // entries lower down.
    let body = top_paint(&quads, scale, point(c.left() + 2., c.bottom() - 40.));
    let x = h.right() - 3.;
    for (what, y) in [
        ("top of the header", h.top() + 2.),
        ("its middle", h.top() + h.size.height / 2.),
        ("just above its bottom edge", h.bottom() - 1.5),
        ("just below its bottom edge", h.bottom() + 1.5),
    ] {
        assert_eq!(
            top_paint(&quads, scale, point(x, y)),
            body,
            "{what}: the header paints what the body paints"
        );
    }
    let (b, beta) = (
        find(cx, &fx, entry_id(&fx.root.join("a/b"))).unwrap(),
        find(cx, &fx, entry_id(&fx.root.join("a/Beta"))).unwrap(),
    );
    assert!(
        near(beta.top() - b.bottom(), px(1.), 0.3),
        "rows sit 1px apart: {b:?} {beta:?}"
    );
    let name = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|t| t.visible() && t.text() == "b" && b.contains(&t.bounds().center()))
            .map(|t| t.bounds())
    })
    .expect("the name is drawn");
    assert!(
        near(name.left() - b.left(), px(33.), 0.6),
        "1 + 8 + 16 + 8 in: {name:?} in {b:?}"
    );
    assert!(
        (f32::from(name.size.height) - 13. * 1.2).abs() < 1.1,
        "13px type: {name:?}"
    );
}

/// PIX-1213 (e) (`MillerColumns.svelte` `.col-header`: `6px 8px` padding, the
/// 11px caption on the body's 1.5 line): the header is 28.5px tall, so the
/// first entry starts 28.5px under the column's top. GPUI drew 24px and
/// every Miller entry sat ~5px (7px at 140%) higher than the WebView's.
#[gpui_kit::test]
fn a_miller_column_header_is_28_5px_tall_so_entries_start_where_the_webviews_do(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ToggleMillerColumns);
    let pane = pane_id(cx, &fx);
    let header = find(cx, &fx, id(format!("miller-header-{pane}-0"))).unwrap();
    let c0 = column(cx, &fx, pane, 0).unwrap();
    let b = find(cx, &fx, entry_id(&fx.root.join("a/b"))).unwrap();
    assert!(
        near(header.size.height, px(28.5), 0.6),
        "6 + 16.5 + 6: {header:?}"
    );
    assert!(
        near(b.top() - c0.top(), px(28.5), 0.6),
        "the first entry sits right under the header: {b:?} in {c0:?}"
    );
}

/// Hidden folders show with hidden files on (A:053), using the file list's
/// rule, and turn off again with it.
/// PS-23 (`MillerColumns.svelte` `.col-entries { overflow-y: auto; padding:
/// 0 4px 4px }`): a column whose entries overflow draws the thin bar over
/// its right edge, its entries ending 4px short of the 8px gutter; a
/// column that fits has no bar and its entries end 4px from its edge.
#[gpui_kit::test]
fn an_overflowing_column_carries_the_thin_bar_in_its_gutter(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for i in 0..40 {
        fs::create_dir(fx.root.join(format!("a/many{i:02}"))).unwrap();
    }
    fx.watcher.changed(&fx.root.join("a"));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    settle(cx, &fx);
    let pane = pane_id(cx, &fx);
    run(cx, &fx, CommandId::ToggleMillerColumns);
    let strip = |cx: &mut TestAppContext, i: usize| {
        with_window(cx, &fx, |w, _| {
            w.try_find(id(format!("miller-vbar-{pane}-{i}")))
                .and_then(|_| {
                    w.within(id(format!("miller-vbar-{pane}-{i}")))
                        .try_find("scrollbar-strip")
                })
                .map(|e| e.bounds())
        })
    };
    let c0 = column(cx, &fx, pane, 0).unwrap();
    let bar = strip(cx, 0).expect("column a overflows: its bar shows");
    assert_eq!(
        bar.right(),
        c0.right() - px(1.),
        "inside the divider: {bar:?}"
    );
    let b = find(cx, &fx, entry_id(&fx.root.join("a/b"))).unwrap();
    assert_eq!(b.right(), bar.left() - px(4.), "{b:?} {bar:?}");
    assert_eq!(strip(cx, 1), None, "column b fits");
    let c1 = column(cx, &fx, pane, 1).unwrap();
    let c = find(cx, &fx, entry_id(&fx.root.join("a/b/c"))).unwrap();
    assert_eq!(c.right(), c1.right() - px(4.));
    with_window(cx, &fx, |w, cx| {
        let pane = fx.ws.read(cx).active_pane().read(cx);
        common::layout::assert_clean(&common::layout::pane_surface(w, pane, cx), "Miller");
    });
}

#[gpui_kit::test]
fn hidden_folders_follow_the_hidden_setting(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::MillerLayers2);
    assert!(!column_texts(cx, &fx, 0).contains(&".hidden".into()));
    run(cx, &fx, CommandId::ToggleHidden);
    assert_eq!(
        column_texts(cx, &fx, 0),
        ["A", ".hidden", "b", "Beta", "dots", "empty"]
    );
    run(cx, &fx, CommandId::ToggleHidden);
    assert!(!column_texts(cx, &fx, 0).contains(&".hidden".into()));
}

/// A click navigates the pane; the columns follow the new folder.
#[gpui_kit::test]
fn clicking_a_column_entry_navigates_the_pane(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::MillerLayers2);
    let beta = fx.root.join("a/Beta");
    with_window(cx, &fx, |w, cx| w.click(entry_id(&beta), cx));
    settle(cx, &fx);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&beta));
    let root_name = s(&fx.root)
        .rsplit(['/', '\\'])
        .next()
        .unwrap()
        .to_uppercase();
    assert_eq!(column_texts(cx, &fx, 0)[0], root_name);
    assert_eq!(column_texts(cx, &fx, 1)[0], "A");
}

/// A:086, `6e7012013`: with Miller columns showing, the arrow keys keep
/// their file-list meaning: Down with nothing selected selects the first
/// entry, Right opens a folder and Left goes to the parent (Yazi on).
#[gpui_kit::test]
fn arrow_keys_keep_their_file_list_meaning_with_miller_columns(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::MillerLayers2);
    let pane = pane_id(cx, &fx);
    assert!(panel(cx, &fx, pane).is_some(), "Miller shows");
    let selected = |cx: &mut TestAppContext| {
        pane_state(cx, &fx, |st| {
            st.selected_entries()
                .into_iter()
                .map(|(p, _)| explorer_gpui::domain::paths::basename(&p).to_string())
                .next()
        })
    };
    let path = |cx: &mut TestAppContext| pane_state(cx, &fx, |st| st.path().to_string());
    // Nothing selected (a click on the background clears it).
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |p, cx| {
            p.state.selection = Default::default();
            cx.notify();
        })
    });
    settle(cx, &fx);
    assert_eq!(selected(cx), None);
    cx.simulate_keystrokes(fx.handle, "down");
    settle(cx, &fx);
    assert_eq!(
        selected(cx).as_deref(),
        Some("leaf.txt"),
        "Down selects the first"
    );
    cx.simulate_keystrokes(fx.handle, "left");
    settle(cx, &fx);
    assert_eq!(path(cx), s(&fx.root.join("a/b")), "Left goes up");
    assert_eq!(selected(cx).as_deref(), Some("c"));
    cx.simulate_keystrokes(fx.handle, "right");
    settle(cx, &fx);
    assert_eq!(path(cx), s(&fx.root.join("a/b/c")), "Right opens it");
}

/// The layer count is per pane: a pane without a choice follows Settings,
/// a choice overrides it, and split panes and new tabs inherit the choice
/// (#229, #1964).
#[gpui_kit::test]
fn the_choice_is_per_pane_and_new_panes_inherit_it(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |s| s.miller_layers = 1);
    let first = pane_id(cx, &fx);
    assert_eq!(column_texts(cx, &fx, 0)[0], "B", "Settings: one layer");
    assert!(column(cx, &fx, first, 1).is_none());

    run(cx, &fx, CommandId::MillerLayers3);
    run(cx, &fx, CommandId::SplitRight);
    let second = pane_id(cx, &fx);
    assert_ne!(first, second);
    assert!(column(cx, &fx, second, 2).is_some(), "a split inherits 3");
    run(cx, &fx, CommandId::MillerLayers0);
    assert!(panel(cx, &fx, second).is_none());
    assert!(
        column(cx, &fx, first, 2).is_some(),
        "the other pane keeps its own"
    );

    run(cx, &fx, CommandId::NewTab);
    let third = pane_id(cx, &fx);
    assert!(panel(cx, &fx, third).is_none(), "a new tab inherits off");
    // Settings no longer reach panes with a choice.
    settings(cx, &fx, |s| s.miller_layers = 2);
    assert!(panel(cx, &fx, third).is_none());
    run(cx, &fx, CommandId::ToggleMillerColumns);
    assert!(
        column(cx, &fx, third, 2).is_some(),
        "toggle restores the count last chosen"
    );
}

/// #2436: the number of columns is a setting, which panes without a choice of
/// their own follow, and a count chosen in a pane is saved for the toggle.
#[gpui_kit::test]
fn the_number_of_columns_is_saved(cx: &mut TestAppContext) {
    use explorer_gpui::domain::settings::{SettingKey, SettingValue};
    let fx = fixture(cx);
    let pane = pane_id(cx, &fx);
    let saved = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let s = &AppState::get(cx).settings;
            (s.miller_layers, s.miller_layers_preferred)
        })
    };
    settings(cx, &fx, |s| {
        *s = s.with(SettingKey::MillerColumns, SettingValue::Number(3.))
    });
    assert!(column(cx, &fx, pane, 2).is_some(), "three columns");
    assert_eq!(saved(cx), (3, 3));
    run(cx, &fx, CommandId::MillerLayers1);
    assert_eq!(saved(cx), (3, 1), "other panes keep the setting's count");
    run(cx, &fx, CommandId::ToggleMillerColumns);
    assert_eq!(saved(cx), (3, 1), "off is not a count to restore");
    run(cx, &fx, CommandId::ToggleMillerColumns);
    assert!(column(cx, &fx, pane, 0).is_some() && column(cx, &fx, pane, 1).is_none());
}

/// A watched column re-reads after the watcher reports a change, after
/// its debounce; a hidden column is not watched (native
/// `miller-column-freshness`, A:056, A:097).
#[gpui_kit::test]
fn a_watched_column_rereads_after_an_outside_change(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::MillerLayers2);
    fs::create_dir(fx.root.join("a/new")).unwrap();
    settle(cx, &fx);
    assert!(
        !column_texts(cx, &fx, 0).contains(&"new".into()),
        "not yet seen"
    );
    assert_eq!(
        fx.watcher.changed(&fx.root.join("a")),
        1,
        "the column is watched"
    );
    settle(cx, &fx);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(column_texts(cx, &fx, 0).contains(&"new".into()));

    run(cx, &fx, CommandId::MillerLayers1);
    assert_eq!(
        fx.watcher.changed(&fx.root.join("a")),
        0,
        "a column out of view is not watched"
    );
}

/// A drop moves into the folder: onto an entry, into that folder; onto a
/// column's background, into the column's folder (`miller-columns.spec`
/// "background drop", A:024). The change shows at once in every column
/// that lists the affected folders, with no watcher event (#598).
#[gpui_kit::test]
fn drops_move_into_entries_and_column_folders(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::MillerLayers2);
    let pane = pane_id(cx, &fx);
    // A Miller entry dragged onto a folder in another column.
    let beta = entry_id(&fx.root.join("a/Beta"));
    let empty = entry_id(&fx.root.join("a/b/empty"));
    with_window(cx, &fx, |w, cx| w.drag_to(beta.clone(), empty.clone(), cx));
    settle(cx, &fx);
    assert!(fx.root.join("a/b/empty/Beta").is_dir(), "moved in");
    assert!(
        !column_texts(cx, &fx, 0).contains(&"Beta".into()),
        "its old column re-read without a watcher"
    );

    // A list entry dropped on a column's empty space.
    let leaf = list_entry_id(&fx.root.join("a/b/c/leaf.txt"));
    let col = id(format!("miller-col-{pane}-0"));
    with_window(cx, &fx, |w, cx| w.drag_to(leaf.clone(), col.clone(), cx));
    settle(cx, &fx);
    assert!(
        fx.root.join("a/leaf.txt").is_file(),
        "into the column's folder"
    );
    assert!(!fx.root.join("a/b/c/leaf.txt").exists());
}

/// A folder dragged out of a Miller column onto the sidebar's Bookmarks
/// pins it (`miller-to-bookmarks`): the store gains the folder and the
/// column's folder stays where it is.
#[gpui_kit::test]
fn a_miller_folder_dragged_onto_bookmarks_is_pinned(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::MillerLayers2);
    let beta = fx.root.join("a/Beta");
    let pinned = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            AppState::get(cx)
                .store
                .bookmarks
                .contains(&s(&fx.root.join("a/Beta")))
        })
    };
    assert!(!pinned(cx), "not pinned yet");
    let section = id("side-section-Bookmarks".into());
    with_window(cx, &fx, |w, cx| w.drag_to(entry_id(&beta), section, cx));
    settle(cx, &fx);
    assert!(pinned(cx), "the folder is pinned");
    assert!(beta.is_dir(), "pinning moves nothing");
    assert!(
        find(cx, &fx, entry_id(&beta)).is_some(),
        "and its column still lists it"
    );
}

/// An ancestor dragged from a column onto the list's background (the folder
/// it contains) is skipped, not reported as a failed paste; the folder
/// stays where it is.
#[gpui_kit::test]
fn an_ancestor_dropped_on_the_list_background_is_skipped(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::MillerLayers2);
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let toasts: Rc<std::cell::RefCell<Vec<String>>> = Rc::default();
    let sink = toasts.clone();
    cx.update(|cx| {
        cx.subscribe(
            &pane,
            move |_, ev: &explorer_gpui::ui::pane::PaneEvent, _| {
                if let explorer_gpui::ui::pane::PaneEvent::Toast(_, msg) = ev {
                    sink.borrow_mut().push(msg.to_string());
                }
            },
        )
        .detach()
    });
    let b = find(cx, &fx, entry_id(&fx.root.join("a/b"))).expect("a/b in a column");
    let leaf = find(cx, &fx, list_entry_id(&fx.root.join("a/b/c/leaf.txt"))).unwrap();
    let background = gpui_kit::point(leaf.center().x, leaf.bottom() + px(120.));
    with_window(cx, &fx, |w, cx| w.drag(b.center(), background, cx));
    settle(cx, &fx);
    assert!(toasts.borrow().is_empty(), "{:?}", toasts.borrow());
    assert!(fx.root.join("a/b/c/leaf.txt").is_file());
    assert_eq!(
        pane_state(cx, &fx, |p| p.path().to_string()),
        s(&fx.root.join("a/b/c"))
    );
}

/// Hide empty folders leaves out folders with no visible entries, but never
/// the one on the path; what counts as visible follows the hidden setting.
#[gpui_kit::test]
fn hide_empty_leaves_out_empty_folders_but_never_the_path(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    navigate(cx, &fx, &fx.root.join("a/b/empty"));
    run(cx, &fx, CommandId::MillerLayers2);
    assert_eq!(column_texts(cx, &fx, 1), ["B", "c", "empty"]);
    run(cx, &fx, CommandId::ToggleMillerHideEmpty);
    assert_eq!(
        column_texts(cx, &fx, 0),
        ["A", "b"],
        "empty/, dots/ (hidden only) and Beta/ are empty"
    );
    assert_eq!(
        column_texts(cx, &fx, 1),
        ["B", "c", "empty"],
        "the folder on the path stays"
    );
    run(cx, &fx, CommandId::ToggleHidden);
    assert_eq!(
        column_texts(cx, &fx, 0),
        ["A", "b", "dots"],
        "with hidden files on, dots/ has an entry (.hidden/ itself is empty)"
    );
    run(cx, &fx, CommandId::ToggleMillerHideEmpty);
    assert_eq!(
        column_texts(cx, &fx, 0),
        ["A", ".hidden", "b", "Beta", "dots", "empty"],
        "off again: every folder"
    );
}

/// The right edge resizes the panel within 120-600 px and the width is
/// saved on release (`miller-resize.spec`).
#[gpui_kit::test]
fn dragging_the_edge_resizes_within_bounds_and_persists(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::MillerLayers2);
    let pane = pane_id(cx, &fx);
    let stored = |cx: &mut TestAppContext| {
        fx.ws
            .read_with(cx, |_, cx| AppState::get(cx).settings.miller_width)
    };
    let drag_by = |cx: &mut TestAppContext, to_x: Pixels| {
        let p = panel(cx, &fx, pane).unwrap();
        let y = p.origin.y + p.size.height / 2.;
        let edge = p.right() - px(2.);
        with_window(cx, &fx, |w, cx| {
            w.drag(Point::new(edge, y), Point::new(to_x, y), cx)
        });
        settle(cx, &fx);
        panel(cx, &fx, pane).unwrap()
    };
    let p = panel(cx, &fx, pane).unwrap();
    let wider = drag_by(cx, p.right() + px(100.));
    assert!(near(wider.size.width, px(300.), 3.), "grew: {wider:?}");
    assert!(near(px(stored(cx)), wider.size.width, 0.5), "saved");
    let narrow = drag_by(cx, p.left() + px(10.));
    assert_eq!(narrow.size.width, px(120.), "held at the minimum");
    assert_eq!(stored(cx), 120.);
    let wide = drag_by(cx, px(1190.));
    assert_eq!(wide.size.width, px(600.), "capped at the maximum");
    assert_eq!(stored(cx), 600.);
}

/// LB:resize-handle: the Miller edge handle shows its accent bar only after
/// the 250ms hover delay, as the sidebar's does, and drops it at once.
#[gpui_kit::test]
fn the_edge_handle_lights_after_the_hover_delay(cx: &mut TestAppContext) {
    use common::paint::band_paints;
    let fx = fixture(cx);
    run(cx, &fx, CommandId::MillerLayers2);
    let pane = pane_id(cx, &fx);
    let accent = cx.read(|cx| ui::theme::Tokens::get(cx).t.accent);
    let accent = gpui_kit::Rgba {
        r: accent.0 as f32 / 255.0,
        g: accent.1 as f32 / 255.0,
        b: accent.2 as f32 / 255.0,
        a: accent.3 as f32 / 255.0,
    }
    .into();
    let band = find(cx, &fx, id(format!("miller-resize-{pane}"))).expect("handle");
    let away = point(px(5.), px(5.));
    let move_to = |cx: &mut TestAppContext, at: Point<Pixels>| {
        with_window(cx, &fx, |w, cx| {
            w.dispatch_event(
                gpui_kit::MouseMoveEvent {
                    position: at,
                    pressed_button: None,
                    modifiers: gpui_kit::Modifiers::default(),
                }
                .to_platform_input(),
                cx,
            );
        });
        settle(cx, &fx);
    };
    move_to(cx, away);
    assert!(!band_paints(cx, fx.handle, band, accent), "at rest");
    move_to(cx, band.center());
    assert!(
        !band_paints(cx, fx.handle, band, accent),
        "not before the delay"
    );
    cx.executor().advance_clock(Duration::from_millis(300));
    settle(cx, &fx);
    assert!(band_paints(cx, fx.handle, band, accent), "lit after it");
    move_to(cx, away);
    assert!(!band_paints(cx, fx.handle, band, accent), "dropped at once");
}

/// `.col-chevron`: each entry ends in the WebView's 7px chevron, centred
/// in its row at the row's right padding.
#[gpui_kit::test]
fn miller_entries_end_in_the_7px_chevron(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ToggleMillerColumns);
    for name in ["a/b", "a/Beta"] {
        let path = fx.root.join(name);
        let row = find(cx, &fx, entry_id(&path)).expect("entry");
        let chevron = find(cx, &fx, id(format!("miller-chevron-{}", s(&path))))
            .unwrap_or_else(|| panic!("{name} chevron"));
        assert_eq!(chevron.size, gpui_kit::size(px(7.), px(7.)), "{chevron:?}");
        assert!(
            near(chevron.center().y, row.center().y, 0.5),
            "centred: {chevron:?}"
        );
        assert!(
            near(chevron.right(), row.right() - px(9.), 0.5),
            "8px padding + border: {chevron:?} in {row:?}"
        );
    }
}

/// A manually hidden folder leaves its Miller column while those stay
/// hidden, and comes back with Show Manually Hidden (`filterEntries`).
#[gpui_kit::test]
fn manually_hidden_folders_leave_their_column(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| {
        let mut hidden = explorer_gpui::domain::manual_hidden::ManualHidden::default();
        hidden.hide(&s(&fx.root.join("a")), ["Beta"]);
        cx.global_mut::<AppState>().manual_hidden = Arc::new(hidden);
    });
    run(cx, &fx, CommandId::ToggleMillerColumns);
    assert_eq!(column_texts(cx, &fx, 0), ["A", "b", "dots", "empty"]);
    settings(cx, &fx, |s| s.show_manually_hidden = true);
    assert_eq!(
        column_texts(cx, &fx, 0),
        ["A", "b", "Beta", "dots", "empty"]
    );
}

/// A column's watch registers on the blocking pool, never the UI thread
/// (PV-a2-W1): while it hangs (a hung mount) the panel still toggles, the
/// column is read only once watched (SUB-2, the WebView's `load` awaits
/// `watching.ready`), a registration for a column hidden meanwhile is
/// dropped when it lands, and showing the column again watches it.
#[gpui_kit::test]
fn a_hung_column_watch_registration_leaves_the_window_working(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let a = fx.root.join("a");
    fx.watcher.stall(&a);
    run(cx, &fx, CommandId::MillerLayers2);
    assert!(
        !column_texts(cx, &fx, 0).contains(&"b".into()),
        "the column is read once its watch registered"
    );
    assert_eq!(fx.watcher.changed(&a), 0, "not registered yet");
    run(cx, &fx, CommandId::MillerLayers1);
    fx.watcher.release(&a);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    assert_eq!(fx.watcher.live(&a), 0, "the late registration is dropped");
    run(cx, &fx, CommandId::MillerLayers2);
    assert_eq!(fx.watcher.changed(&a), 1, "shown again, it is watched");
}

/// A column the platform refuses to watch is asked for again at the next
/// update of the columns (PV-a2-W1).
#[gpui_kit::test]
fn a_refused_column_watch_is_tried_again(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let a = fx.root.join("a");
    fx.watcher.refuse(&a, true);
    run(cx, &fx, CommandId::MillerLayers2);
    assert_eq!(fx.watcher.live(&a), 0);
    fx.watcher.refuse(&a, false);
    run(cx, &fx, CommandId::MillerLayers3);
    assert_eq!(fx.watcher.live(&a), 1, "the next update registered it");
}

/// The file menu's row `label` (`menu-row` index), clicked.
fn menu_click(cx: &mut TestAppContext, fx: &Fixture, label: &str) {
    use gpui_kit::test::TestWindowExt as _;
    let want = ElementId::from(SharedString::from("popup-menu"));
    let ix = with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want) && t.text() == label)
            .find_map(|t| {
                t.path().iter().rev().find_map(|id| match id {
                    ElementId::NamedInteger(name, ix) if name.as_ref() == "menu-row" => {
                        Some(*ix as usize)
                    }
                    _ => None,
                })
            })
            .unwrap_or_else(|| panic!("no {label:?} row"))
    });
    with_window(cx, fx, |w, cx| w.within("popup-menu").click(ix, cx));
    settle(cx, fx);
}

/// `miller-columns-mutations.spec` "removes a moved sibling": a column
/// folder's context menu cuts it, Ctrl+V moves it into the browsed folder,
/// and it leaves its column at once (`handleContextMenu`,
/// `withExternalEntry`).
#[gpui_kit::test]
fn a_column_folders_menu_cuts_it_and_paste_moves_it_out_of_its_column(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::MillerLayers2);
    let beta = fx.root.join("a/Beta");
    assert!(column_texts(cx, &fx, 0).contains(&"Beta".into()));
    with_window(cx, &fx, |w, cx| w.right_click(entry_id(&beta), cx));
    settle(cx, &fx);
    menu_click(cx, &fx, "Cut");
    cx.simulate_keystrokes(fx.handle, "ctrl-v");
    settle(cx, &fx);
    assert!(
        fx.root.join("a/b/c/Beta").is_dir(),
        "moved into the browsed folder"
    );
    assert!(!beta.exists());
    assert!(
        !column_texts(cx, &fx, 0).contains(&"Beta".into()),
        "its column re-read without a watcher"
    );
    assert!(find(cx, &fx, list_entry_id(&fx.root.join("a/b/c/Beta"))).is_some());
}

/// RM-17 (`preview-command.spec` "Miller folder Enter/Space navigates
/// independently of the selected file"): with Folder Peek off (flat Miller
/// columns) and a file selected in the list, Enter or Space on a focused
/// column folder goes into that folder; it neither opens the file nor shows
/// the preview. Shift+Tab from the list reaches the entries, which then show
/// the focus ring.
#[gpui_kit::test]
fn enter_or_space_on_a_focused_column_folder_navigates_without_previewing(cx: &mut TestAppContext) {
    for key in ["enter", "space"] {
        let fx = fixture_with(cx, |s| s.folder_peek = false);
        run(cx, &fx, CommandId::MillerLayers1);
        let leaf = fx.root.join("a/b/c/leaf.txt");
        with_window(cx, &fx, |w, cx| w.click(list_entry_id(&leaf), cx));
        settle(cx, &fx);
        cx.executor().advance_clock(Duration::from_secs(1));
        let empty = s(&fx.root.join("a/b/empty"));
        let focused = |cx: &mut TestAppContext| {
            let ws = fx.ws.clone();
            let empty = empty.clone();
            with_window(cx, &fx, move |w, cx| {
                ws.read(cx)
                    .active_pane()
                    .read(cx)
                    .miller_focus(&empty)
                    .is_some_and(|h| h.is_focused(w))
            })
        };
        // Every sorting column header is a stop on the way.
        let mut steps = 0;
        while !focused(cx) {
            steps += 1;
            assert!(
                steps <= 20,
                "{key}: Shift+Tab never reached the column folder"
            );
            cx.simulate_keystrokes(fx.handle, "shift-tab");
            settle(cx, &fx);
        }
        assert!(
            find(cx, &fx, "miller-focus-ring").is_some(),
            "{key}: the keyboard ring shows on it"
        );
        // As the platform sends it: the press, then the release (Space
        // presses a button on its release).
        let keystroke = gpui_kit::Keystroke::parse(key).unwrap();
        with_window(cx, &fx, |w, cx| {
            w.dispatch_event(
                gpui_kit::PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            w.dispatch_event(
                gpui_kit::PlatformInput::KeyUp(gpui_kit::KeyUpEvent { keystroke }),
                cx,
            );
        });
        settle(cx, &fx);
        assert_eq!(
            pane_state(cx, &fx, |st| st.path().to_string()),
            empty,
            "{key}"
        );
        assert!(
            fx.opened.lock().unwrap().is_empty(),
            "{key}: no file opened"
        );
        assert!(
            with_window(cx, &fx, |w, _| w.try_find("preview-pane").is_none()),
            "{key}: no preview"
        );
    }
}

/// Watch-before-list (SUB-2): a column is read once its watch registered,
/// so a folder made while it registers shows.
#[gpui_kit::test]
fn a_folder_made_while_a_columns_watch_registers_shows(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let a = fx.root.join("a");
    fx.watcher.stall(&a);
    run(cx, &fx, CommandId::MillerLayers2);
    assert!(
        !column_texts(cx, &fx, 0).contains(&"b".into()),
        "not read yet"
    );
    fs::create_dir(a.join("zz-new")).unwrap();
    fx.watcher.release(&a);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    assert_eq!(fx.watcher.live(&a), 1, "now watched");
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    assert!(
        column_texts(cx, &fx, 0).contains(&"zz-new".into()),
        "a folder made while the column's watch registered shows: {:?}",
        column_texts(cx, &fx, 0)
    );
}

/// RM-17: with Folder Peek off (flat Miller columns), Tab walks forward
/// through the column's entries and out of them (no focus trap): from the
/// first folder to the next, and from the last to whatever follows the panel.
#[gpui_kit::test]
fn tab_walks_through_the_column_entries_and_out(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |s| s.folder_peek = false);
    run(cx, &fx, CommandId::MillerLayers1);
    let (c, empty) = (s(&fx.root.join("a/b/c")), s(&fx.root.join("a/b/empty")));
    let focused = |cx: &mut TestAppContext, path: &str| {
        let ws = fx.ws.clone();
        let path = path.to_string();
        with_window(cx, &fx, move |w, cx| {
            ws.read(cx)
                .active_pane()
                .read(cx)
                .miller_focus(&path)
                .is_some_and(|h| h.is_focused(w))
        })
    };
    let handle = fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).miller_focus(&c));
    let handle = handle.expect("the entry's focus");
    with_window(cx, &fx, move |w, cx| handle.focus(w, cx));
    settle(cx, &fx);
    assert!(focused(cx, &c));
    cx.simulate_keystrokes(fx.handle, "tab");
    settle(cx, &fx);
    assert!(focused(cx, &empty), "Tab moves to the next folder");
    cx.simulate_keystrokes(fx.handle, "tab");
    settle(cx, &fx);
    assert!(
        !focused(cx, &c) && !focused(cx, &empty),
        "Tab leaves the column after its last folder"
    );
    assert_eq!(
        pane_state(cx, &fx, |st| st.path().to_string()),
        s(&fx.root.join("a/b/c")),
        "Tab navigates nowhere"
    );
}

/// A column shown again while its last read is still in flight shows that
/// read when it lands, and reads again once its new watch registered: a
/// folder made after that read began, with no watcher event, shows.
#[gpui_kit::test]
fn a_column_shown_while_its_read_is_in_flight_hears_what_that_read_missed(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| cx.global_mut::<AppState>().listing_latency = Duration::from_millis(300));
    run(cx, &fx, CommandId::MillerLayers2);
    run(cx, &fx, CommandId::MillerLayers1);
    run(cx, &fx, CommandId::MillerLayers2);
    fs::create_dir(fx.root.join("a/zz-new")).unwrap();
    for _ in 0..10 {
        cx.executor().advance_clock(Duration::from_millis(200));
        settle(cx, &fx);
    }
    assert!(
        column_texts(cx, &fx, 0).contains(&"zz-new".into()),
        "{:?}",
        column_texts(cx, &fx, 0)
    );
}

/// RN-7 / DV-TAB-1: the panel's separator (`MillerColumns.svelte`'s
/// `ResizeHandle`, `role="separator" tabindex="0"` after the columns) is
/// the Tab stop after the last column (the tree's single stop with Folder
/// Peek on, or the last entry with it off), drawing its ring; Left and Right
/// step the width by 10px and Home and End jump to its bounds
/// (`resizeSizeFromKey`), saved as the preference.
#[gpui_kit::test]
fn tab_reaches_the_columns_separator_and_its_keys_resize_the_panel(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::MillerLayers1);
    let pane = pane_id(cx, &fx);
    let handle = fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).miller_tree_focus());
    with_window(cx, &fx, move |w, cx| handle.focus(w, cx));
    settle(cx, &fx);
    let ring = |cx: &mut TestAppContext| {
        with_window(cx, &fx, |w, _| {
            w.within(id(format!("miller-{pane}")))
                .try_find("resize-focus-ring")
                .is_some()
        })
    };
    assert!(!ring(cx), "no ring on the entry's separator yet");
    cx.simulate_keystrokes(fx.handle, "tab");
    settle(cx, &fx);
    assert!(ring(cx), "Tab reaches the separator, ringed");
    let width = |cx: &mut TestAppContext| {
        let saved = cx.update(|cx| cx.global::<AppState>().settings.miller_width);
        let drawn = panel(cx, &fx, pane).unwrap().size.width;
        assert!(near(drawn, px(saved), 1.), "drawn {drawn:?}, saved {saved}");
        saved
    };
    assert_eq!(width(cx), 200.);
    for (key, want) in [
        ("right", 210.),
        ("left", 200.),
        ("left", 190.),
        ("end", 600.),
        ("right", 600.),
        ("home", 120.),
        ("left", 120.),
    ] {
        cx.simulate_keystrokes(fx.handle, key);
        settle(cx, &fx);
        assert_eq!(width(cx), want, "{key}");
    }
    assert!(ring(cx), "the separator keeps the keyboard");
    assert_eq!(
        pane_state(cx, &fx, |st| st.path().to_string()),
        s(&fx.root.join("a/b/c")),
        "its keys navigate nowhere"
    );
}

// ── Miller folder tree (#2625) ──────────────────────────────────────────────

/// Fixture matching the issue's layout:
///   home/{docs/{archive/, notes/{2025/, 2026/{drafts/, january.md}}, photos/},
///         music/{jazz/, rock/}}
fn tree_fixture(cx: &mut TestAppContext, settings: impl FnOnce(&mut Settings)) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    for d in [
        "home/docs/archive",
        "home/docs/notes/2025",
        "home/docs/notes/2026/drafts",
        "home/docs/photos",
        "home/music/jazz",
        "home/music/rock",
    ] {
        fs::create_dir_all(root.join(d)).unwrap();
    }
    fs::write(root.join("home/docs/notes/2026/january.md"), "jan").unwrap();
    fs::write(root.join("home/docs/notes/2026/february.md"), "feb").unwrap();
    fs::write(root.join("home/docs/readme.txt"), "hi").unwrap();
    let start = s(&root.join("home/docs/notes"));
    let watcher = ManualWatcher::default();
    let opened = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = opened.clone();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.settings.new_tab_home = false;
        state.settings.miller_layers = 2;
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = s(&root.join("home"));
        state.watcher = Rc::new(watcher.clone());
        state.launcher = Arc::new(move |p: &Path, _: Option<u32>| {
            log.lock().unwrap().push(p.to_path_buf());
            Ok(())
        });
        settings(&mut state.settings);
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
        opened,
    };
    settle(cx, &fx);
    fx
}

fn menu_labels(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let want = ElementId::from(SharedString::from("popup-menu"));
    with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| t.text().to_string())
            .collect()
    })
}

/// #2625: clicking a folder in the tree opens it and expands it; clicking the
/// current folder toggles expansion; double-clicking opens once without
/// collapsing; files never appear in the tree; no carets appear even with
/// `folder_peek_carets` on; tree expansion is separate from file-list peeks.
#[gpui_kit::test]
fn miller_tree_clicking_expanding_double_click_and_separate_peeks(cx: &mut TestAppContext) {
    let fx = tree_fixture(cx, |s| s.folder_peek_carets = true);
    let docs = fx.root.join("home/docs");
    let notes = docs.join("notes");
    let y2026 = notes.join("2026");
    let drafts = y2026.join("drafts");
    let photos = docs.join("photos");

    // Initial state: outer col = HOME, last col = DOCS (folders only, no readme.txt).
    assert_eq!(column_texts(cx, &fx, 0), ["HOME", "docs", "music"]);
    assert_eq!(column_texts(cx, &fx, 1), ["DOCS", "archive", "notes", "photos"]);
    assert!(
        find(cx, &fx, id(format!("caret-{}", s(&notes)))).is_none(),
        "no carets in the tree even when Show Folder Peek Carets is on"
    );

    // Clicking the current folder (`notes`) expands it without moving the file list.
    with_window(cx, &fx, |w, cx| w.click(entry_id(&notes), cx));
    settle(cx, &fx);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&notes));
    assert_eq!(
        column_texts(cx, &fx, 1),
        ["DOCS", "archive", "notes", "2025", "2026", "photos"]
    );
    // Separate from file-list Folder Peek: `notes` is expanded in tree, not in file-list peek.
    assert!(pane_state(cx, &fx, |st| st.miller_expanded.contains(&s(&notes))));
    assert!(pane_state(cx, &fx, |st| !st.is_expanded(&s(&notes))));

    // Double-clicking an unopened folder (`2026`) opens it ONCE and keeps it expanded
    // (the second click must not collapse it); files (`january.md`) are never shown.
    with_window(cx, &fx, |w, cx| w.double_click(entry_id(&y2026), cx));
    settle(cx, &fx);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&y2026));
    assert_eq!(
        column_texts(cx, &fx, 1),
        ["DOCS", "archive", "notes", "2025", "2026", "drafts", "photos"],
        "2026 opened and stayed expanded, showing drafts/ only (no .md files)"
    );
    assert_eq!(column_texts(cx, &fx, 0)[0], "HOME", "root stayed at DOCS");

    // Clicking the folder you are already in (`2026`) collapses it, then expands it again.
    with_window(cx, &fx, |w, cx| w.click(entry_id(&y2026), cx));
    settle(cx, &fx);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&y2026));
    assert!(find(cx, &fx, entry_id(&drafts)).is_none(), "collapsed");
    with_window(cx, &fx, |w, cx| w.click(entry_id(&y2026), cx));
    settle(cx, &fx);
    assert!(find(cx, &fx, entry_id(&drafts)).is_some(), "expanded again");

    // Clicking a different folder (`photos`) opens it in the file list and keeps root DOCS.
    with_window(cx, &fx, |w, cx| w.click(entry_id(&photos), cx));
    settle(cx, &fx);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&photos));
    assert_eq!(column_texts(cx, &fx, 1)[0], "DOCS");
}

/// #2625: every row of the root table in the live UI, including the
/// `~/docs/notes` → `~/music` → Back case, Forward, the history menu, Up to
/// root (highlighting the column header) and Up above root, clicking the
/// current breadcrumb without moving the file list, and clicking an outer
/// column.
#[gpui_kit::test]
fn miller_tree_root_rules_back_forward_history_menu_and_breadcrumbs(cx: &mut TestAppContext) {
    let fx = tree_fixture(cx, |_| {});
    let pane = pane_id(cx, &fx);
    let home = fx.root.join("home");
    let docs = home.join("docs");
    let notes = docs.join("notes");
    let y2026 = notes.join("2026");
    let drafts = y2026.join("drafts");
    let music = home.join("music");

    // 1. Open from file list: double-click `2026`, then `drafts` -> root stays DOCS,
    // parents (`notes`, `2026`) auto-expand in the tree.
    with_window(cx, &fx, |w, cx| w.double_click(list_entry_id(&y2026), cx));
    settle(cx, &fx);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&y2026));
    assert_eq!(column_texts(cx, &fx, 1)[0], "DOCS");
    assert!(find(cx, &fx, entry_id(&y2026)).is_some(), "notes auto-expanded");

    with_window(cx, &fx, |w, cx| w.double_click(list_entry_id(&drafts), cx));
    settle(cx, &fx);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&drafts));
    assert_eq!(column_texts(cx, &fx, 1)[0], "DOCS");
    assert!(find(cx, &fx, entry_id(&drafts)).is_some(), "2026 auto-expanded");

    // 2. Back never moves the root while browsing inside the tree.
    run(cx, &fx, CommandId::GoBack);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&y2026));
    assert_eq!(column_texts(cx, &fx, 1)[0], "DOCS");

    // 3. Up within root (`2026` -> `notes`) and Up to root (`notes` -> `docs`):
    // root stays DOCS; in root itself, the DOCS column header is highlighted.
    run(cx, &fx, CommandId::GoUp);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&notes));
    assert_eq!(column_texts(cx, &fx, 1)[0], "DOCS");
    run(cx, &fx, CommandId::GoUp);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&docs));
    assert_eq!(column_texts(cx, &fx, 1)[0], "DOCS", "Up to root keeps root");
    let header_selected = with_window(cx, &fx, |w, _| {
        w.try_find(id(format!("miller-header-{pane}-1")))
            .and_then(|e| e.selected())
    });
    assert_eq!(header_selected, Some(true), "root header highlighted");

    // 4. Up above root (`docs` -> `home`): rebuilt around `home`.
    run(cx, &fx, CommandId::GoUp);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&home));
    assert_ne!(column_texts(cx, &fx, 1)[0], "DOCS", "rebuilt around home");

    // 5. Return to `notes` (with root `docs`), then jump to `~/music` (root `home`),
    // then Back: Back MUST restore root `docs` even though `docs/notes` is inside `home`!
    run(cx, &fx, CommandId::GoBack); // docs (root docs)
    run(cx, &fx, CommandId::GoBack); // notes (root docs)
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&notes));
    assert_eq!(column_texts(cx, &fx, 1)[0], "DOCS");
    navigate(cx, &fx, &music); // Jump -> root becomes HOME
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&music));
    assert_eq!(column_texts(cx, &fx, 1)[0], "HOME");
    run(cx, &fx, CommandId::GoBack);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&notes));
    assert_eq!(
        column_texts(cx, &fx, 1)[0],
        "DOCS",
        "Back restores saved root DOCS, not HOME"
    );
    // Forward restores `music` with root HOME.
    run(cx, &fx, CommandId::GoForward);
    assert_eq!(column_texts(cx, &fx, 1)[0], "HOME");

    // 6. History menu (`go_to_history`) restores the saved root as Back does.
    let notes_slot = pane_state(cx, &fx, |st| {
        st.history_menu()
            .into_iter()
            .find(|i| i.path == s(&notes))
            .unwrap()
            .index
    });
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane()
            .update(cx, |p, cx| p.go_to_history(notes_slot, cx))
    });
    settle(cx, &fx);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&notes));
    assert_eq!(column_texts(cx, &fx, 1)[0], "DOCS");

    // 7. Clicking a folder in an outer column (`music` in HOME) rebuilds around it.
    with_window(cx, &fx, |w, cx| w.click(entry_id(&music), cx));
    settle(cx, &fx);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&music));
    assert_eq!(column_texts(cx, &fx, 1)[0], "HOME");

    // 8. Jump to a folder already in the tree (e.g. breadcrumb / Ctrl+P) rebuilds
    // around it, and clicking the breadcrumb of the current folder moves the root
    // in to its parent without moving the file list.
    run(cx, &fx, CommandId::GoBack); // notes (root DOCS)
    with_window(cx, &fx, |w, cx| w.click(entry_id(&y2026), cx)); // browse -> root stays DOCS
    settle(cx, &fx);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&y2026));
    assert_eq!(column_texts(cx, &fx, 1)[0], "DOCS");
    // Click breadcrumb for `2026` (the current folder: ~ > docs(0) > notes(1) > 2026(2)):
    // file list stays on `2026`, root moves in to `notes`.
    with_window(cx, &fx, |w, cx| w.click("crumb-2", cx));
    settle(cx, &fx);
    assert_eq!(
        pane_state(cx, &fx, |st| st.path().to_string()),
        s(&y2026),
        "file list does not move"
    );
    assert_eq!(
        column_texts(cx, &fx, 1)[0],
        "NOTES",
        "clicking current breadcrumb moves root in to its parent"
    );
}

/// #2625: "Open as Root" appears in the right-click menu of a folder in any
/// Miller column (outer or tree), and only there (never in the file list, and
/// never when Folder Peek is off). It sets the root and opens the folder, Back
/// undoes both, and when already in that folder only the root changes.
#[gpui_kit::test]
fn miller_tree_open_as_root_and_menu_scope(cx: &mut TestAppContext) {
    let fx = tree_fixture(cx, |_| {});
    let home = fx.root.join("home");
    let docs = home.join("docs");
    let notes = docs.join("notes");
    let y2026 = notes.join("2026");
    let music = home.join("music");

    // Right-click a folder in the file list: NO "Open as Root".
    with_window(cx, &fx, |w, cx| w.right_click(list_entry_id(&y2026), cx));
    settle(cx, &fx);
    assert!(
        !menu_labels(cx, &fx).contains(&"Open as Root".into()),
        "file list must not offer Open as Root"
    );
    cx.simulate_keystrokes(fx.handle, "escape");
    settle(cx, &fx);

    // Right-click a folder in the tree (`notes`, which we are ALREADY in):
    // "Open as Root" changes only the root (file list stays on `notes`).
    with_window(cx, &fx, |w, cx| w.right_click(entry_id(&notes), cx));
    settle(cx, &fx);
    assert!(menu_labels(cx, &fx).contains(&"Open as Root".into()));
    menu_click(cx, &fx, "Open as Root");
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&notes));
    assert_eq!(column_texts(cx, &fx, 1)[0], "NOTES");
    assert!(!pane_state(cx, &fx, |st| st.can_go_back()), "same folder: no extra history step");

    // Right-click a different folder in the tree (`2026`) -> Open as Root:
    // opens `2026` AND sets root to `2026`; Back undoes BOTH!
    with_window(cx, &fx, |w, cx| w.right_click(entry_id(&y2026), cx));
    settle(cx, &fx);
    menu_click(cx, &fx, "Open as Root");
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&y2026));
    assert_eq!(column_texts(cx, &fx, 1)[0], "2026");
    run(cx, &fx, CommandId::GoBack);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&notes));
    assert_eq!(column_texts(cx, &fx, 1)[0], "NOTES", "Back restored both folder and root");

    // Right-click a folder in an OUTER column (`docs` in HOME -> reset first so HOME is outer):
    navigate(cx, &fx, &notes); // root = DOCS, outer = HOME (contains music)
    with_window(cx, &fx, |w, cx| w.right_click(entry_id(&music), cx));
    settle(cx, &fx);
    assert!(menu_labels(cx, &fx).contains(&"Open as Root".into()));
    menu_click(cx, &fx, "Open as Root");
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&music));
    assert_eq!(column_texts(cx, &fx, 1)[0], "MUSIC");
    run(cx, &fx, CommandId::GoBack);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&notes));
    assert_eq!(column_texts(cx, &fx, 1)[0], "DOCS");

    // With Folder Peek off, Miller columns do NOT offer "Open as Root".
    settings(cx, &fx, |s| s.folder_peek = false);
    with_window(cx, &fx, |w, cx| w.right_click(entry_id(&notes), cx));
    settle(cx, &fx);
    assert!(
        !menu_labels(cx, &fx).contains(&"Open as Root".into()),
        "Folder Peek off: Miller columns unchanged"
    );
}

/// #2625: keyboard navigation when the tree has focus (one Tab stop, Up/Down,
/// Home/End, Right expands then moves to first child, Left collapses then moves
/// to parent, Left/Right never change the file list, Enter/Space activate like
/// click, and collapsing a folder containing the current one leaves the file
/// list alone while outlining the nearest visible parent).
#[gpui_kit::test]
fn miller_tree_keyboard_and_collapsed_ancestor_outline(cx: &mut TestAppContext) {
    let fx = tree_fixture(cx, |s| s.miller_layers = 1);
    let docs = fx.root.join("home/docs");
    let archive = docs.join("archive");
    let notes = docs.join("notes");
    let y2025 = notes.join("2025");
    let y2026 = notes.join("2026");
    let drafts = y2026.join("drafts");
    let photos = docs.join("photos");

    let tree_focus = fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).miller_tree_focus());
    let tree_focused = |cx: &mut TestAppContext| {
        let h = tree_focus.clone();
        with_window(cx, &fx, move |w, _| h.is_focused(w))
    };

    // Focus the tree directly; Tab leaves in ONE step (single Tab stop).
    with_window(cx, &fx, {
        let h = tree_focus.clone();
        move |w, cx| h.focus(w, cx)
    });
    settle(cx, &fx);
    assert!(tree_focused(cx));
    cx.simulate_keystrokes(fx.handle, "tab");
    settle(cx, &fx);
    assert!(!tree_focused(cx), "tree is one Tab stop, not one per folder");

    // Shift+Tab back into the tree.
    cx.simulate_keystrokes(fx.handle, "shift-tab");
    settle(cx, &fx);
    assert!(tree_focused(cx));

    // Right expands `notes` WITHOUT changing the file list.
    cx.simulate_keystrokes(fx.handle, "right");
    settle(cx, &fx);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&notes));
    assert!(find(cx, &fx, entry_id(&y2025)).is_some(), "Right expanded notes");

    // Right again moves cursor to first child (`2025`), still without changing file list.
    cx.simulate_keystrokes(fx.handle, "right");
    settle(cx, &fx);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&notes));

    // Down moves to `2026`, Enter activates (opens `2026` and expands it).
    cx.simulate_keystrokes(fx.handle, "down");
    settle(cx, &fx);
    cx.simulate_keystrokes(fx.handle, "enter");
    settle(cx, &fx);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&y2026));
    assert!(find(cx, &fx, entry_id(&drafts)).is_some(), "Enter expanded 2026");

    // Right moves to `drafts`, Space opens `drafts` without opening preview.
    cx.simulate_keystrokes(fx.handle, "right");
    settle(cx, &fx);
    cx.simulate_keystrokes(fx.handle, "space");
    settle(cx, &fx);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&drafts));
    assert!(with_window(cx, &fx, |w, _| w.try_find("preview-pane").is_none()));

    // Left on collapsed `drafts` moves to parent `2026` (file list stays `drafts`).
    cx.simulate_keystrokes(fx.handle, "left"); // collapses drafts (it was opened on Space)
    settle(cx, &fx);
    cx.simulate_keystrokes(fx.handle, "left"); // moves to parent 2026
    settle(cx, &fx);
    // Left on expanded `2026` collapses it: file list MUST stay on `drafts`!
    cx.simulate_keystrokes(fx.handle, "left");
    settle(cx, &fx);
    assert_eq!(
        pane_state(cx, &fx, |st| st.path().to_string()),
        s(&drafts),
        "collapsing a folder containing the current one leaves the file list alone"
    );
    assert!(find(cx, &fx, entry_id(&drafts)).is_none());
    // `2026` is now the nearest visible parent and gets an accent outline.
    let y2026_bounds = find(cx, &fx, entry_id(&y2026)).expect("2026 visible");
    let accent = cx.read(|cx| ui::theme::Tokens::get(cx).t.accent);
    let accent_hsla: gpui_kit::Hsla = gpui_kit::Rgba {
        r: accent.0 as f32 / 255.0,
        g: accent.1 as f32 / 255.0,
        b: accent.2 as f32 / 255.0,
        a: accent.3 as f32 / 255.0,
    }
    .into();
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    let has_outline = quads.iter().any(|q| {
        (q.bounds.origin.y.0 / scale - f32::from(y2026_bounds.origin.y)).abs() < 2.0
            && q.border_color == accent_hsla
    });
    assert!(has_outline, "collapsed ancestor `2026` gets an accent outline");

    // Home / End move to `archive` / `photos` without changing file list.
    cx.simulate_keystrokes(fx.handle, "home");
    settle(cx, &fx);
    cx.simulate_keystrokes(fx.handle, "enter");
    settle(cx, &fx);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&archive));

    cx.simulate_keystrokes(fx.handle, "end");
    settle(cx, &fx);
    cx.simulate_keystrokes(fx.handle, "enter");
    settle(cx, &fx);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&photos));
}

/// #2625: two split panes keep separate roots and separate expanded folders.
#[gpui_kit::test]
fn miller_tree_two_panes_keep_separate_roots_and_expanded_folders(cx: &mut TestAppContext) {
    let fx = tree_fixture(cx, |s| s.miller_layers = 1);
    let docs = fx.root.join("home/docs");
    let notes = docs.join("notes");
    let y2026 = notes.join("2026");

    let first_pane = pane_id(cx, &fx);
    // Expand `notes` in first pane.
    with_window(cx, &fx, |w, cx| w.click(entry_id(&notes), cx));
    settle(cx, &fx);
    assert!(column_texts(cx, &fx, 0).contains(&"2026".into()));

    // Split right: second pane starts with its own independent root and expansions.
    run(cx, &fx, CommandId::SplitRight);
    let second_pane = pane_id(cx, &fx);
    assert_ne!(first_pane, second_pane);
    assert!(
        !column_texts(cx, &fx, 0).contains(&"2026".into()),
        "second pane does not share first pane's expanded folders"
    );

    // Change second pane's root to `notes` via Open as Root.
    with_window(cx, &fx, |w, cx| {
        w.within(id(format!("miller-col-{second_pane}-0")))
            .right_click(entry_id(&notes), cx)
    });
    settle(cx, &fx);
    menu_click(cx, &fx, "Open as Root");
    assert_eq!(column_texts(cx, &fx, 0)[0], "NOTES", "second pane root is NOTES");

    // First pane still has root DOCS and `notes` expanded with `2026` visible.
    let first_col = column(cx, &fx, first_pane, 0).unwrap();
    let first_texts = texts_in(cx, &fx, first_col);
    assert_eq!(first_texts[0], "DOCS", "first pane kept its own root");
    assert!(
        first_texts.contains(&"2026".into()),
        "first pane kept its own expansions: {first_texts:?}"
    );
    let _ = y2026;
}

/// #2625: expanded folders update when they change on disk, and deleting or
/// renaming the root rebuilds around the folder the pane falls back to.
#[gpui_kit::test]
fn miller_tree_updates_expanded_folders_on_disk_and_rebuilds_when_root_vanishes(
    cx: &mut TestAppContext,
) {
    let fx = tree_fixture(cx, |_| {});
    let home = fx.root.join("home");
    let docs = home.join("docs");
    let notes = docs.join("notes");

    // Expand `notes` in the tree, then move to sibling `photos` so `notes` is
    // watched solely because it is expanded in the tree.
    with_window(cx, &fx, |w, cx| w.click(entry_id(&notes), cx));
    settle(cx, &fx);
    with_window(cx, &fx, |w, cx| w.click(entry_id(&docs.join("photos")), cx));
    settle(cx, &fx);
    assert!(column_texts(cx, &fx, 1).contains(&"2026".into()));

    // Create a new subfolder inside expanded `notes` on disk and trigger watcher.
    fs::create_dir(notes.join("2027")).unwrap();
    assert_eq!(fx.watcher.changed(&notes), 1, "expanded folder is watched");
    settle(cx, &fx);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(
        column_texts(cx, &fx, 1).contains(&"2027".into()),
        "expanded folder updated on disk change"
    );

    // Rename the root (`docs` -> `docs-renamed`) on disk and notify watcher:
    // pane falls back to `home` and rebuilds the root around `home`.
    fs::rename(&docs, home.join("docs-renamed")).unwrap();
    fx.watcher.changed(&home);
    fx.watcher.changed(&docs.join("photos"));
    settle(cx, &fx);
    cx.executor().advance_clock(Duration::from_millis(300));
    settle(cx, &fx);
    assert_eq!(pane_state(cx, &fx, |st| st.path().to_string()), s(&home));
    assert_ne!(
        column_texts(cx, &fx, 1)[0],
        "DOCS",
        "vanished root rebuilt around fallback folder"
    );
}

/// #2625: hidden files, manually hidden folders, Hide Empty, drag-and-drop and
/// context menus work at nested levels of the tree; scrolling only happens
/// when a newly opened folder is out of view.
#[gpui_kit::test]
fn miller_tree_filters_dnd_and_scroll_reveal_at_nested_levels(cx: &mut TestAppContext) {
    let fx = tree_fixture(cx, |s| s.miller_layers = 1);
    let docs = fx.root.join("home/docs");
    let notes = docs.join("notes");
    let y2026 = notes.join("2026");
    let drafts = y2026.join("drafts");
    let photos = docs.join("photos");
    fs::create_dir(notes.join(".secret")).unwrap();
    fs::create_dir(notes.join("manual-hide")).unwrap();
    fs::create_dir(notes.join("empty-sub")).unwrap();
    fs::write(notes.join("2025/note.txt"), "x").unwrap();

    // Manually hide `manual-hide` inside `notes`.
    cx.update(|cx| {
        let mut hidden = explorer_gpui::domain::manual_hidden::ManualHidden::default();
        hidden.hide(&s(&notes), ["manual-hide"]);
        cx.global_mut::<AppState>().manual_hidden = Arc::new(hidden);
    });

    // Expand `notes`.
    with_window(cx, &fx, |w, cx| w.click(entry_id(&notes), cx));
    settle(cx, &fx);
    let texts = column_texts(cx, &fx, 0);
    assert!(!texts.contains(&".secret".into()), "dotfolder hidden at depth 1");
    assert!(
        !texts.contains(&"manual-hide".into()),
        "manually hidden folder hidden at depth 1"
    );
    assert!(texts.contains(&"empty-sub".into()));

    // Toggle Hide Empty: `empty-sub` leaves, `2025` & `2026` stay.
    run(cx, &fx, CommandId::ToggleMillerHideEmpty);
    assert!(
        !column_texts(cx, &fx, 0).contains(&"empty-sub".into()),
        "Hide Empty applies at depth 1"
    );
    assert!(column_texts(cx, &fx, 0).contains(&"2025".into()));
    run(cx, &fx, CommandId::ToggleMillerHideEmpty);

    // Toggle Hidden: `.secret` appears at depth 1.
    run(cx, &fx, CommandId::ToggleHidden);
    assert!(column_texts(cx, &fx, 0).contains(&".secret".into()));
    run(cx, &fx, CommandId::ToggleHidden);

    // Drag a nested folder (`2025`) onto `photos` in the tree -> moves it.
    with_window(cx, &fx, |w, cx| {
        w.drag_to(entry_id(&notes.join("2025")), entry_id(&photos), cx)
    });
    settle(cx, &fx);
    assert!(photos.join("2025").is_dir(), "nested folder dragged onto tree folder");
    assert!(!notes.join("2025").exists());

    // Scroll reveal: add many folders so the tree overflows, verify opening a
    // visible folder does NOT scroll, and opening an offscreen folder DOES scroll.
    for i in 0..45 {
        fs::create_dir(docs.join(format!("z-dir-{i:02}"))).unwrap();
    }
    fx.watcher.changed(&docs);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    let scroll = fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).miller_scroll(&s(&docs)))
        .expect("tree scroll handle");
    let before = scroll.offset().y;
    // Open `drafts` via file list while `y2026` is already near the top (in view).
    with_window(cx, &fx, |w, cx| w.click(entry_id(&y2026), cx));
    settle(cx, &fx);
    with_window(cx, &fx, |w, cx| w.double_click(list_entry_id(&drafts), cx));
    settle(cx, &fx);
    assert_eq!(scroll.offset().y, before, "in-view folder must not scroll the tree");

    // Open `z-dir-44` via Browse (from `docs` file list): out of view -> scrolls!
    run(cx, &fx, CommandId::GoUp); // 2026
    run(cx, &fx, CommandId::GoUp); // notes
    run(cx, &fx, CommandId::GoUp); // docs (root stays DOCS)
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |p, cx| {
            p.navigate_with(
                &s(&docs.join("z-dir-44")),
                explorer_gpui::domain::miller::NavKind::Browse,
                cx,
            )
        })
    });
    settle(cx, &fx);
    assert!(
        scroll.offset().y < before,
        "out-of-view folder scrolls into view: before={before:?}, after={:?}",
        scroll.offset().y
    );
}

/// #2625: 1, 2 and 3 columns work inline AND in the Floating Islands left
/// island, with clean layout invariants; custom theme line colours and Bevel
/// dotted lines both render cleanly.
#[gpui_kit::test]
fn miller_tree_1_2_3_columns_inline_island_and_themes(cx: &mut TestAppContext) {
    let fx = tree_fixture(cx, |s| {
        s.miller_layers = 1;
        s.show_sidebar = false;
    });
    let pane = pane_id(cx, &fx);
    let docs = fx.root.join("home/docs");
    let notes = docs.join("notes");
    let y2026 = notes.join("2026");

    // Expand two levels in the tree.
    with_window(cx, &fx, |w, cx| w.click(entry_id(&notes), cx));
    settle(cx, &fx);
    with_window(cx, &fx, |w, cx| w.click(entry_id(&y2026), cx));
    settle(cx, &fx);

    // 1, 2 and 3 columns inline (Default layout) — layout invariants stay clean.
    for (cmd, want) in [
        (CommandId::MillerLayers1, 1usize),
        (CommandId::MillerLayers2, 2),
        (CommandId::MillerLayers3, 3),
    ] {
        run(cx, &fx, cmd);
        assert!(column(cx, &fx, pane, want - 1).is_some(), "inline {want} cols");
        assert!(column(cx, &fx, pane, want).is_none());
        assert!(find(cx, &fx, entry_id(&y2026.join("drafts"))).is_some());
        with_window(cx, &fx, |w, cx| {
            let pane = fx.ws.read(cx).active_pane().read(cx);
            common::layout::assert_clean(
                &common::layout::pane_surface(w, pane, cx),
                &format!("Miller tree inline {want}"),
            );
        });
    }

    // Floating Islands left island (`miller-island`) with 1, 2, 3 columns.
    settings(cx, &fx, |s| s.layout_theme = "floating-islands".into());
    for (cmd, want) in [
        (CommandId::MillerLayers1, 1usize),
        (CommandId::MillerLayers2, 2),
        (CommandId::MillerLayers3, 3),
    ] {
        run(cx, &fx, cmd);
        assert!(
            find(cx, &fx, "miller-island").is_some(),
            "island hosts {want} columns"
        );
        assert!(column(cx, &fx, pane, want - 1).is_some());
        assert!(find(cx, &fx, entry_id(&y2026.join("drafts"))).is_some());
    }

    // Custom theme overriding `--tree-line` and `--tree-line-active` paints both.
    cx.update(|cx| {
        let user = vec![(
            "miller-lines.css".to_string(),
            r#"[data-theme="miller-lines"] {
                color-scheme: dark;
                --theme-name: "Miller Lines";
                --tree-line: #ff2288;
                --tree-line-active: #22ff88;
            }"#
            .to_string(),
        )];
        let state = cx.global_mut::<AppState>();
        state.themes = explorer_gpui::domain::theme::ThemeCatalog::new(&user);
        state.settings.layout_theme = "default".into();
        state.settings.theme = "miller-lines".into();
    });
    settle(cx, &fx);
    let to_hsla = |rgb: u32| -> gpui_kit::Hsla {
        let c = explorer_gpui::domain::theme::Rgba::hex(rgb);
        gpui_kit::Rgba {
            r: c.0 as f32 / 255.0,
            g: c.1 as f32 / 255.0,
            b: c.2 as f32 / 255.0,
            a: 1.0,
        }
        .into()
    };
    let (has_inactive, has_active) = with_window(cx, &fx, |w, _| {
        let quads = w.painted_quads();
        let inactive = to_hsla(0xff2288);
        let active = to_hsla(0x22ff88);
        (
            quads.iter().any(|q| q.background == inactive.into()),
            quads.iter().any(|q| q.background == active.into()),
        )
    });
    assert!(has_inactive, "custom --tree-line painted for outer open group");
    assert!(has_active, "custom --tree-line-active painted for active group");

    // 3D-edge layout (Bevel) renders dotted tree lines cleanly without panic.
    settings(cx, &fx, |s| s.layout_theme = "bevel".into());
    assert!(find(cx, &fx, entry_id(&y2026.join("drafts"))).is_some());
}

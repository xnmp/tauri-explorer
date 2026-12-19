//! Headless UI tests for the Details columns (`details-column-menu-zoom`,
//! `details-length-column`, `details-opened-column`, `image-resolution`'s
//! column toggle, `details-resolution-{focus,ring,scroll,virtual-scroll}`):
//! the header's column menu, which columns and cells show, and a wide
//! grid's horizontal position while the keyboard moves through it.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use explorer_gpui::domain::details_columns::ColumnVisibility;
use explorer_gpui::domain::settings::Settings;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, InputEvent as _,
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, ScrollDelta, SharedString,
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
    common::wire(p)
}

/// root/{docs/, clip.mp4, notes.txt, photo.png, z000..z299.txt}
fn fixture(cx: &mut TestAppContext, settings: impl FnOnce(&mut Settings)) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("docs")).unwrap();
    for f in ["clip.mp4", "notes.txt", "photo.png"] {
        fs::write(root.join(f), "x").unwrap();
    }
    for i in 0..300 {
        fs::write(root.join(format!("z{i:03}.txt")), "").unwrap();
    }
    let start = s(&root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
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

fn find(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> Option<Bounds<Pixels>> {
    let id = id.into();
    cx.update_window(fx.handle, move |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

fn id(text: impl Into<String>) -> SharedString {
    SharedString::from(text.into())
}

fn entry(fx: &Fixture, name: &str) -> SharedString {
    id(format!("entry-{}", s(&fx.root.join(name))))
}

fn header(cx: &mut TestAppContext, fx: &Fixture, label: &str) -> Option<Bounds<Pixels>> {
    find(cx, fx, id(format!("col-{label}")))
}

fn press(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>, button: MouseButton) {
    with_window(cx, fx, |w, cx| {
        w.dispatch_event(
            MouseDownEvent {
                button,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        w.dispatch_event(
            MouseUpEvent {
                button,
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

/// Right-clicks the Details header `x` pixels from its left edge (or 24 px
/// from its right edge) and returns the press point.
fn open_menu(cx: &mut TestAppContext, fx: &Fixture, at_edge: bool) -> Point<Pixels> {
    let h = find(cx, fx, "details-header").expect("Details header");
    let list = list_bounds(cx, fx);
    let x = if at_edge {
        list.right().min(h.right()) - px(24.)
    } else {
        h.left() + px(120.)
    };
    let at = point(x, h.center().y);
    press(cx, fx, at, MouseButton::Right);
    assert!(
        find(cx, fx, "column-menu").is_some(),
        "the column menu opened"
    );
    assert!(
        find(cx, fx, "popup-menu").is_none(),
        "not the folder's menu"
    );
    at
}

/// The column menu's row for `label`, in `OptionalColumn::ALL` order.
fn column_item(label: &str) -> usize {
    explorer_gpui::domain::details_columns::OptionalColumn::ALL
        .iter()
        .position(|c| c.label() == label)
        .unwrap_or_else(|| panic!("{label} is a column"))
}

fn list_bounds(cx: &mut TestAppContext, fx: &Fixture) -> Bounds<Pixels> {
    let id_ = fx.ws.read_with(cx, |ws, cx| ws.active_pane().read(cx).id);
    find(cx, fx, id(format!("pane-{id_}"))).expect("the list")
}

fn texts_in(cx: &mut TestAppContext, fx: &Fixture, bounds: Bounds<Pixels>) -> Vec<String> {
    with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| {
                t.visible() && !t.text().is_empty() && bounds.contains(&t.bounds().center())
            })
            .map(|t| t.text().to_string())
            .collect()
    })
}

fn near(a: Pixels, b: Pixels, tolerance: f32) -> bool {
    (f32::from(a) - f32::from(b)).abs() <= tolerance
}

fn visibility(cx: &mut TestAppContext, fx: &Fixture) -> ColumnVisibility {
    fx.ws
        .read_with(cx, |_, cx| AppState::get(cx).settings.column_visibility)
}

/// The column popup opens at the pointer at 80%, 130% and 100% zoom, in
/// place of the folder menu (`details-column-menu-zoom.spec`).
#[gpui_kit::test]
fn the_column_menu_opens_at_the_pointer_at_any_zoom(cx: &mut TestAppContext) {
    for zoom in [80, 130, 100] {
        let fx = fixture(cx, |s| s.zoom_level = zoom as f64);
        let at = open_menu(cx, &fx, false);
        let menu = find(cx, &fx, "column-menu").unwrap();
        assert!(
            near(menu.left(), at.x, 2.) && near(menu.top(), at.y, 2.),
            "{zoom}%: menu at {:?}, press at {at:?}",
            menu.origin
        );
        // Items span the menu.
        let item = with_window(cx, &fx, |w, _| {
            w.within("column-menu").find(column_item("Size")).bounds()
        });
        assert!(near(
            item.size.width,
            menu.size.width - px(2.) - px(8.) * zoom as f32 / 100.,
            2.
        ));
    }
}

/// Near the window's edge the menu stays on screen; each item hides and
/// restores its column's header and every cell; a press outside closes it.
#[gpui_kit::test]
fn the_menu_stays_onscreen_and_toggles_each_column(cx: &mut TestAppContext) {
    let fx = fixture(cx, |s| s.zoom_level = 130.);
    open_menu(cx, &fx, true);
    let menu = find(cx, &fx, "column-menu").unwrap();
    let window = with_window(cx, &fx, |w, _| w.viewport_size());
    assert!(
        menu.left() >= px(0.)
            && menu.top() >= px(0.)
            && menu.right() <= window.width
            && menu.bottom() <= window.height,
        "inside the window: {menu:?} in {window:?}"
    );
    // At 100% every cell of the notes.txt row is in view.
    press(cx, &fx, point(px(600.), px(700.)), MouseButton::Left);
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 100.));
    settle(cx, &fx);
    let notes = entry(&fx, "notes.txt");
    // The text a column draws in the notes.txt row.
    let cell_text = |cx: &mut TestAppContext, label: &str| -> Option<Vec<String>> {
        let column = header(cx, &fx, label)?;
        let row = find(cx, &fx, notes.clone()).unwrap();
        let cell = Bounds::from_corners(
            point(column.left(), row.top()),
            point(column.right(), row.bottom()),
        );
        Some(texts_in(cx, &fx, cell))
    };
    for label in ["Date modified", "Type", "Size"] {
        let shown = cell_text(cx, label).unwrap_or_else(|| panic!("{label} shown"));
        assert_eq!(shown.len(), 1, "{label}: one cell text {shown:?}");
        let row_texts = |cx: &mut TestAppContext| {
            let row = find(cx, &fx, notes.clone()).unwrap();
            texts_in(cx, &fx, row)
        };
        if find(cx, &fx, "column-menu").is_none() {
            open_menu(cx, &fx, true);
        }
        with_window(cx, &fx, |w, cx| {
            w.within("column-menu").click(column_item(label), cx)
        });
        settle(cx, &fx);
        assert!(
            find(cx, &fx, "column-menu").is_none(),
            "an item closes the menu"
        );
        assert!(header(cx, &fx, label).is_none(), "{label} hidden");
        assert!(!row_texts(cx).contains(&shown[0]), "{label} cells gone");
        open_menu(cx, &fx, true);
        with_window(cx, &fx, |w, cx| {
            w.within("column-menu").click(column_item(label), cx)
        });
        settle(cx, &fx);
        assert_eq!(cell_text(cx, label), Some(shown), "{label} restored");
    }
    assert_eq!(visibility(cx, &fx), ColumnVisibility::default());
    open_menu(cx, &fx, false);
    press(cx, &fx, point(px(600.), px(700.)), MouseButton::Left);
    assert!(
        find(cx, &fx, "column-menu").is_none(),
        "a press outside closes it"
    );
}

/// Length shows by default, also for settings saved before it existed,
/// and keeps blank cells for folders and documents; Date opened is hidden
/// by default and offered in the menu; Resolution toggles and persists
/// (`details-length-column`, `details-opened-column`, `image-resolution`).
#[gpui_kit::test]
fn length_resolution_and_date_opened_follow_their_toggles(cx: &mut TestAppContext) {
    let old: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(r#"{"columnVisibility": {"date": true, "type": true, "size": true}}"#)
            .unwrap();
    let restored = explorer_gpui::model::settings_file::settings_from(&old);
    let fx = fixture(cx, move |s| *s = restored);
    let length = header(cx, &fx, "Length").expect("Length shows for old settings");
    assert!(header(cx, &fx, "Resolution").is_some());
    assert!(
        header(cx, &fx, "Date opened").is_none(),
        "hidden by default"
    );
    for name in ["docs", "notes.txt"] {
        let row = find(cx, &fx, entry(&fx, name)).unwrap();
        let cell = Bounds::from_corners(
            point(length.left(), row.top()),
            point(length.right(), row.bottom()),
        );
        assert!(texts_in(cx, &fx, cell).is_empty(), "{name}: blank Length");
    }

    open_menu(cx, &fx, false);
    let menu = find(cx, &fx, "column-menu").unwrap();
    let offered = texts_in(cx, &fx, menu);
    for label in [
        "Date modified",
        "Type",
        "Size",
        "Length",
        "Resolution",
        "Date opened",
    ] {
        assert!(
            offered.contains(&label.to_string()),
            "{label} offered: {offered:?}"
        );
    }
    with_window(cx, &fx, |w, cx| {
        w.within("column-menu")
            .click(column_item("Date opened"), cx)
    });
    settle(cx, &fx);
    assert!(header(cx, &fx, "Date opened").is_some());
    assert!(visibility(cx, &fx).opened);
    open_menu(cx, &fx, false);
    with_window(cx, &fx, |w, cx| {
        w.within("column-menu").click(column_item("Resolution"), cx)
    });
    settle(cx, &fx);
    assert!(header(cx, &fx, "Resolution").is_none());
    assert!(!visibility(cx, &fx).resolution, "saved in the settings");
    assert!(
        header(cx, &fx, "Length").is_some(),
        "hiding Resolution leaves Length"
    );
}

/// Each column resizes through its own separator; the others keep their
/// width (`details-length-column` "resizes through its own separator").
#[gpui_kit::test]
fn length_resizes_through_its_own_separator(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    let size_before = header(cx, &fx, "Size").unwrap().size.width;
    let resolution_before = header(cx, &fx, "Resolution").unwrap().size.width;
    let handle = find(cx, &fx, "resize-4").expect("Length's separator");
    let length_cell = find(cx, &fx, "col-cell-4").unwrap();
    let at = handle.center();
    with_window(cx, &fx, |w, cx| w.drag(at, point(at.x + px(60.), at.y), cx));
    settle(cx, &fx);
    let after = find(cx, &fx, "col-cell-4").unwrap();
    assert!(
        near(after.size.width, length_cell.size.width + px(60.), 2.),
        "{length_cell:?} -> {after:?}"
    );
    assert_eq!(header(cx, &fx, "Size").unwrap().size.width, size_before);
    assert_eq!(
        header(cx, &fx, "Resolution").unwrap().size.width,
        resolution_before,
        "Resolution keeps its own width"
    );
}

/// The Details grid's horizontal offset: how far it is scrolled right.
fn h_offset(cx: &mut TestAppContext, fx: &Fixture) -> f32 {
    let scroller = find(cx, fx, "details-scroll").unwrap();
    let grid = find(cx, fx, "details-grid").unwrap();
    f32::from(scroller.left() - grid.left())
}

fn scroll_right(cx: &mut TestAppContext, fx: &Fixture) -> f32 {
    with_window(cx, fx, |w, cx| {
        w.scroll(
            "details-scroll",
            ScrollDelta::Pixels(point(px(-5000.), px(0.))),
            cx,
        )
    });
    settle(cx, fx);
    h_offset(cx, fx)
}

fn cursor(cx: &mut TestAppContext, fx: &Fixture) -> Option<String> {
    fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane()
            .read(cx)
            .state
            .selection
            .cursor()
            .map(str::to_string)
    })
}

/// Scrolled to its last columns, a wide grid stays there while a click
/// and the arrow keys move through the rows, and through Ctrl+End /
/// Ctrl+Home jumps across the virtual list
/// (`details-resolution-scroll`, `details-resolution-virtual-scroll`).
#[gpui_kit::test]
fn keyboard_moves_keep_the_grid_scrolled_sideways(cx: &mut TestAppContext) {
    let fx = fixture(cx, |s| s.zoom_level = 130.);
    // Rows keep their height when the grid scrolls sideways.
    let first = find(cx, &fx, entry(&fx, "docs")).unwrap();
    let offset = scroll_right(cx, &fx);
    assert!(offset > 0.0, "the grid is wider than the pane");
    let resolution = header(cx, &fx, "Resolution").unwrap();
    let list = list_bounds(cx, &fx);
    assert!(
        resolution.right() <= list.right() + px(1.),
        "Resolution in view"
    );

    press(
        cx,
        &fx,
        point(resolution.center().x, first.center().y),
        MouseButton::Left,
    );
    assert_eq!(
        cursor(cx, &fx),
        Some(s(&fx.root.join("docs"))),
        "the sideways scroll left the rows where they were"
    );
    assert_eq!(h_offset(cx, &fx), offset, "a click keeps the offset");
    keys(cx, &fx, "down");
    assert_eq!(cursor(cx, &fx), Some(s(&fx.root.join("clip.mp4"))));
    assert_eq!(h_offset(cx, &fx), offset, "an arrow keeps it");
    keys(cx, &fx, "ctrl-end");
    assert_eq!(cursor(cx, &fx), Some(s(&fx.root.join("z299.txt"))));
    let last = find(cx, &fx, entry(&fx, "z299.txt")).expect("revealed");
    assert!(last.bottom() <= list.bottom() + px(1.));
    assert_eq!(h_offset(cx, &fx), offset, "a jump to the end keeps it");
    keys(cx, &fx, "ctrl-home");
    assert_eq!(cursor(cx, &fx), Some(s(&fx.root.join("docs"))));
    assert_eq!(h_offset(cx, &fx), offset, "and back to the top");
}

/// Focusing a wide grid from elsewhere does not scroll it sideways: the
/// focused row's icon, name and leading focus ring stay inside the pane
/// (`details-resolution-focus`, `details-resolution-ring`).
#[gpui_kit::test]
fn focusing_a_wide_grid_keeps_the_name_and_ring_in_view(cx: &mut TestAppContext) {
    let fx = fixture(cx, |s| s.zoom_level = 150.);
    keys(cx, &fx, "down");
    assert_eq!(h_offset(cx, &fx), 0.0);
    // Focus leaves for the address bar and comes back.
    keys(cx, &fx, "ctrl-l");
    keys(cx, &fx, "escape");
    keys(cx, &fx, "down");
    assert_eq!(h_offset(cx, &fx), 0.0, "the grid did not scroll sideways");
    let list = list_bounds(cx, &fx);
    let c = cursor(cx, &fx).expect("a cursor row");
    let row = find(cx, &fx, id(format!("entry-{c}"))).unwrap();
    assert!(
        row.left() >= list.left() - px(0.5),
        "the row, its ring, icon and name start inside the pane: {row:?} {list:?}"
    );
}

/// The text the Resolution column draws in `name`'s row.
fn resolution_cell(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> Vec<String> {
    let column = header(cx, fx, "Resolution").expect("Resolution shown");
    let row = find(cx, fx, entry(fx, name)).unwrap();
    let cell = Bounds::from_corners(
        point(column.left(), row.top()),
        point(column.right(), row.bottom()),
    );
    texts_in(cx, fx, cell)
}

/// Waits (real time: the header read runs on the platform runtime) until
/// `name`'s Resolution cell reads `want`.
fn await_resolution(cx: &mut TestAppContext, fx: &Fixture, name: &str, want: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        settle(cx, fx);
        let shown = resolution_cell(cx, fx, name);
        if shown == [want] {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{name}: Resolution {shown:?}, wanted {want}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Resolution reads each image's header through the platform's
/// `image_resolution` (`ImageResolutionCell.svelte`): "W × H px" for a
/// readable image, the dash for a malformed one and for other files, and a
/// rewritten image is read again.
#[gpui_kit::test]
fn resolution_shows_the_image_header_size(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let fx = fixture(cx, |_| {});
    image::RgbaImage::new(7, 3)
        .save(fx.root.join("a-pic.png"))
        .unwrap();
    // Reload the listing so the new file shows.
    keys(cx, &fx, "f5");
    await_resolution(cx, &fx, "a-pic.png", "7 \u{d7} 3 px");
    await_resolution(cx, &fx, "photo.png", "\u{2014}");
    assert_eq!(resolution_cell(cx, &fx, "notes.txt"), ["\u{2014}"]);
    assert_eq!(resolution_cell(cx, &fx, "docs"), ["\u{2014}"]);

    image::RgbaImage::new(9, 2)
        .save(fx.root.join("a-pic.png"))
        .unwrap();
    keys(cx, &fx, "f5");
    await_resolution(cx, &fx, "a-pic.png", "9 \u{d7} 2 px");
}

/// `details-resolution-scroll` and `details-resolution-virtual-scroll`:
/// real 1920×1080 images show "1920 × 1080 px" while the grid is scrolled
/// sideways, and a click, an arrow, Ctrl+End across the virtual list and
/// Ctrl+Home keep the offset with each cursor row's Resolution text inside
/// the pane.
#[gpui_kit::test]
fn the_scrolled_resolution_column_stays_in_view_through_keyboard_jumps(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let fx = fixture(cx, |s| s.zoom_level = 130.);
    for name in ["a-wide.png", "b-wide.png", "zz-last.png"] {
        image::RgbaImage::new(1920, 1080)
            .save(fx.root.join(name))
            .unwrap();
    }
    keys(cx, &fx, "f5");
    let hd = "1920 \u{d7} 1080 px";
    let offset = scroll_right(cx, &fx);
    assert!(offset > 0.0, "the grid is wider than the pane");
    let list = list_bounds(cx, &fx);
    let in_view = |cx: &mut TestAppContext, name: &str| {
        let column = header(cx, &fx, "Resolution").expect("Resolution shown");
        assert!(
            column.left() >= list.left() - px(1.) && column.right() <= list.right() + px(1.),
            "Resolution inside the pane: {column:?} {list:?}"
        );
        let row = find(cx, &fx, entry(&fx, name)).expect("row drawn");
        assert!(row.top() >= list.top() - px(1.) && row.bottom() <= list.bottom() + px(1.));
        await_resolution(cx, &fx, name, hd);
    };
    in_view(cx, "a-wide.png");
    let first = find(cx, &fx, entry(&fx, "a-wide.png")).unwrap();
    let column = header(cx, &fx, "Resolution").unwrap();
    press(
        cx,
        &fx,
        point(column.center().x, first.center().y),
        MouseButton::Left,
    );
    assert_eq!(cursor(cx, &fx), Some(s(&fx.root.join("a-wide.png"))));
    assert_eq!(h_offset(cx, &fx), offset, "a click keeps the offset");
    in_view(cx, "a-wide.png");
    keys(cx, &fx, "down");
    assert_eq!(cursor(cx, &fx), Some(s(&fx.root.join("b-wide.png"))));
    assert_eq!(h_offset(cx, &fx), offset, "an arrow keeps it");
    in_view(cx, "b-wide.png");
    keys(cx, &fx, "ctrl-end");
    assert_eq!(cursor(cx, &fx), Some(s(&fx.root.join("zz-last.png"))));
    assert!(
        find(cx, &fx, entry(&fx, "a-wide.png")).is_none(),
        "the first row left the virtual window"
    );
    assert_eq!(h_offset(cx, &fx), offset, "a jump to the end keeps it");
    in_view(cx, "zz-last.png");
    keys(cx, &fx, "ctrl-home");
    assert_eq!(cursor(cx, &fx), Some(s(&fx.root.join("docs"))));
    assert_eq!(h_offset(cx, &fx), offset, "and back to the top");
    in_view(cx, "a-wide.png");
}

/// `EntryNameLabel.svelte` `.name-details`: names are 13px on the body's
/// 1.5 line height (a 19.5px line), not GPUI's 14px-ish default at 1.618;
/// and glyphs are greyscale-antialiased (`-webkit-font-smoothing:
/// antialiased`).
#[gpui_kit::test]
fn details_names_are_13px_on_a_1_5_line_with_greyscale_glyphs(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    let row = find(cx, &fx, entry(&fx, "notes.txt")).unwrap();
    let name = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|t| t.visible() && t.text() == "notes.txt" && row.contains(&t.bounds().center()))
            .map(|t| t.bounds())
    })
    .expect("name drawn");
    assert!(
        (f32::from(name.size.height) - 19.5).abs() <= 0.25,
        "13px x 1.5: {name:?}"
    );
    assert!(
        (name.center().y - row.center().y).abs() <= px(1.),
        "centred in its row: {name:?} / {row:?}"
    );
    let mode = cx.update(|cx| cx.text_rendering_mode());
    assert_eq!(mode, gpui_kit::TextRenderingMode::Grayscale);
}

/// `.column-resize-handle::after`: each column boundary draws a 1px hairline
/// inset 20% top and bottom, at the column's right edge. It used to have
/// zero height (a percentage padding resolved against the column's width).
#[gpui_kit::test]
fn header_separators_draw_a_hairline_at_each_column_edge(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    for (i, label) in ["Name", "Date modified", "Type", "Size"]
        .into_iter()
        .enumerate()
    {
        let cell = find(cx, &fx, id(format!("col-cell-{i}"))).unwrap();
        let sep = find(cx, &fx, ("col-sep", i)).unwrap_or_else(|| panic!("{label} separator"));
        assert_eq!(sep.size.width, px(1.), "{label}: {sep:?}");
        assert!(
            (sep.size.height - cell.size.height * 0.6).abs() <= px(0.5),
            "{label}: 60% of the header's height: {sep:?} in {cell:?}"
        );
        assert!(
            (sep.top() - (cell.top() + cell.size.height * 0.2)).abs() <= px(0.5),
            "{label}: inset 20%: {sep:?}"
        );
        assert_eq!(sep.left(), cell.right(), "{label}: on the column edge");
    }
}

/// `326b4ce76` (#1644): the hairline each header boundary draws is visible,
/// not just laid out: the theme's divider over the header's fill, painted
/// on the column edge (a transparent or header-coloured line would pass the
/// geometry test above) and nowhere beside it, in a light and a dark theme.
#[gpui_kit::test]
fn header_separators_paint_the_divider_colour_on_the_edge(cx: &mut TestAppContext) {
    use common::paint::{f32_bounds, painted_quads, same, top_paint, Paint};
    for theme in ["light", "dark"] {
        let fx = fixture(cx, |s| s.theme = theme.into());
        let want = cx.read(|cx| {
            explorer_gpui::ui::theme::hsla(explorer_gpui::ui::pane::header_separator(
                &explorer_gpui::ui::theme::Tokens::get(cx).t,
            ))
        });
        let header_fill = cx.read(|cx| {
            explorer_gpui::ui::theme::hsla(explorer_gpui::ui::theme::Tokens::get(cx).t.background)
        });
        assert!(
            !same(want, header_fill),
            "{theme}: the line differs from the header"
        );
        let (quads, scale) = painted_quads(cx, fx.handle);
        for (i, label) in ["Name", "Date modified", "Type", "Size"]
            .into_iter()
            .enumerate()
        {
            let sep = f32_bounds(find(cx, &fx, ("col-sep", i)).unwrap());
            let y = sep.top() + sep.size.height / 2.;
            let on = top_paint(&quads, scale, point(sep.left() + 0.5, y));
            assert!(
                matches!(on, Some(Paint::Solid(c)) if same(c, want)),
                "{theme} {label}: the divider colour on the edge, got {on:?}"
            );
            // Two pixels either side is the header's own fill.
            for dx in [-2.5, 3.5] {
                let beside = top_paint(&quads, scale, point(sep.left() + dx, y));
                assert!(
                    matches!(beside, Some(Paint::Solid(c)) if same(c, header_fill)),
                    "{theme} {label}: the header's fill beside the line ({dx}), got {beside:?}"
                );
            }
        }
    }
}

/// `dd1555459`, `7bd3e2c2a`: the Details header is an opaque fill, so rows
/// scrolled up under it never show through: under a theme with a
/// translucent window body (aurora, where the WebView's rapture/acrylic
/// themes failed) every sampled point of the header paints a fully opaque
/// colour, and no row's text lies inside it once the list is scrolled.
#[gpui_kit::test]
fn the_details_header_is_opaque_over_scrolled_rows(cx: &mut TestAppContext) {
    use common::paint::{f32_bounds, painted_quads, top_paint, Paint};
    for theme in ["light", "aurora"] {
        let fx = fixture(cx, |s| s.theme = theme.into());
        let at_top = find(cx, &fx, entry(&fx, "docs")).expect("first row");
        keys(cx, &fx, "down");
        keys(cx, &fx, "ctrl-end");
        assert!(
            find(cx, &fx, entry(&fx, "z299.txt")).is_some(),
            "{theme}: scrolled to the end"
        );
        assert!(
            find(cx, &fx, entry(&fx, "docs")).is_none()
                || find(cx, &fx, entry(&fx, "docs")).unwrap().top() != at_top.top(),
            "{theme}: the rows moved"
        );
        let head = find(cx, &fx, "details-header").expect("the header");
        let (quads, scale) = painted_quads(cx, fx.handle);
        let list = list_bounds(cx, &fx);
        let b = f32_bounds(Bounds::from_corners(
            point(head.left().max(list.left()), head.top()),
            point(head.right().min(list.right()), head.bottom()),
        ));
        // The part of the header the pane shows, clear of its bottom rule
        // and its edges.
        let ys = [
            b.top() + 1.5,
            b.top() + b.size.height / 2.,
            b.bottom() - 3.5,
        ];
        let xs = [
            b.left() + 1.5,
            b.left() + b.size.width / 2.,
            b.right() - 1.5,
        ];
        for y in ys {
            for x in xs {
                let paint = top_paint(&quads, scale, point(x, y));
                assert!(
                    matches!(paint, Some(Paint::Solid(c)) if c.a > 0.999),
                    "{theme}: the header is opaque at ({x}, {y}), got {paint:?}"
                );
            }
        }
        let leaked = with_window(cx, &fx, |w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| {
                    // A row wholly behind the header; one straddling its
                    // bottom edge shows below it, as in the WebView.
                    t.visible()
                        && t.text().ends_with(".txt")
                        && head.contains(&t.bounds().center())
                        && t.bounds().bottom() <= head.bottom()
                })
                .map(|t| t.text().to_string())
                .collect::<Vec<_>>()
        });
        assert!(
            leaked.is_empty(),
            "{theme}: rows under the header: {leaked:?}"
        );
    }
}

/// PX-H10: the rows' `.virtual-viewport` has no padding (`VirtualList.svelte`;
/// `DetailsView.svelte` passes no `viewportPadding`), so the first row starts
/// on the header's bottom edge and the last, scrolled to the end, ends on the
/// list's. The shell padded the rows 4px (parity run 2026-12-13-143452,
/// main-details at 140%: the first row's text at y138 against the WebView's
/// y132, the header in place).
#[gpui_kit::test]
fn the_first_row_starts_on_the_headers_bottom_edge(cx: &mut TestAppContext) {
    for zoom in [100., 140.] {
        let fx = fixture(cx, |s| s.zoom_level = zoom);
        let header = find(cx, &fx, "details-header").expect("the header");
        let first = find(cx, &fx, entry(&fx, "docs")).expect("the first row");
        assert!(
            (first.top() - header.bottom()).abs() <= px(0.5),
            "{zoom}%: the first row {first:?} under the header {header:?}"
        );
        keys(cx, &fx, "down");
        keys(cx, &fx, "ctrl-end");
        let last = find(cx, &fx, entry(&fx, "z299.txt")).expect("the last row");
        let port = find(cx, &fx, "details-rows-port").expect("the rows' port");
        assert!(
            (last.bottom() - port.bottom()).abs() <= px(0.5),
            "{zoom}%: the last row {last:?} ends on the list's edge {port:?}"
        );
        let pane = cx.update(|cx| fx.ws.read(cx).active_pane());
        cx.update_window(fx.handle, |_, w, cx| {
            common::layout::assert_clean(
                &common::layout::pane_surface(w, pane.read(cx), cx),
                &format!("Details at {zoom}%"),
            )
        })
        .unwrap();
    }
}

/// PIX-3(a): WebKit places the 32px rows at 44.8px steps at 140%, each
/// edge snapped where it falls; a rounded 45px row height drifted 3px by
/// row 18 (`main-details`), and the 19-row fixture overflowed by it.
#[gpui_kit::test]
fn rows_step_their_fractional_pitch_at_140_percent(cx: &mut TestAppContext) {
    let fx = fixture(cx, |s| s.zoom_level = 140.);
    let names: Vec<String> = ["docs", "clip.mp4", "notes.txt", "photo.png"]
        .into_iter()
        .map(String::from)
        .chain((0..10).map(|i| format!("z{i:03}.txt")))
        .collect();
    let first = find(cx, &fx, entry(&fx, &names[0])).expect("the first row");
    for (k, name) in names.iter().enumerate() {
        let row = find(cx, &fx, entry(&fx, name)).expect("a row in view");
        let want = (k as f32 * 44.8).round();
        let top = f32::from(row.top() - first.top());
        assert!(
            (top - want).abs() <= 0.5,
            "row {k} ({name}) {top}px below the first, WebKit's {want}"
        );
        let bottom = ((k + 1) as f32 * 44.8).round();
        assert!(
            (f32::from(row.bottom() - first.top()) - bottom).abs() <= 0.5,
            "row {k} ends where the next starts: {row:?}"
        );
    }
    let pane = cx.update(|cx| fx.ws.read(cx).active_pane());
    cx.update_window(fx.handle, |_, w, cx| {
        common::layout::assert_clean(
            &common::layout::pane_surface(w, pane.read(cx), cx),
            "Details pitched at 140%",
        )
    })
    .unwrap();
}

/// Polish #35: with the grid wider than the pane, the horizontal bar takes
/// its own gutter, so the last row, scrolled fully into view, ends above
/// the bar instead of half under it, at each zoom.
#[gpui_kit::test]
fn the_last_row_ends_above_the_horizontal_scrollbar(cx: &mut TestAppContext) {
    for zoom in [100., 130., 150.] {
        let fx = fixture(cx, |s| s.zoom_level = zoom);
        assert!(
            scroll_right(cx, &fx) > 0.0,
            "{zoom}%: the grid is wider than the pane"
        );
        keys(cx, &fx, "ctrl-end");
        let bar = with_window(cx, &fx, |w, _| {
            w.within("details-hbar")
                .try_find("scrollbar-strip")
                .map(|e| e.bounds())
        })
        .expect("the horizontal bar's strip");
        let last = find(cx, &fx, entry(&fx, "z299.txt")).expect("the last row drawn");
        assert!(
            last.bottom() <= bar.top() + px(0.5),
            "{zoom}%: the last row {last:?} ends above the bar {bar:?}"
        );
        let port = find(cx, &fx, "details-rows-port").unwrap();
        assert!(
            port.bottom() <= bar.top() + px(0.5),
            "{zoom}%: rows clip above the bar"
        );
    }
}

/// PIX-1213 (g), `LB:themed-scrollbars` (`+page.svelte` `::-webkit-scrollbar-thumb`
/// rules): the thumb is a 2px `--text-tertiary` 55% line at rest, 4px in the
/// accent at 60% while the pointer is anywhere over the scroller (the
/// split-pane-hover scene: 7px at 140% in the WebView, 3px in GPUI), and 6px
/// in the accent on the thumb itself.
#[gpui_kit::test]
fn the_thumb_widens_while_the_pointer_is_over_the_scroller(cx: &mut TestAppContext) {
    use common::paint::painted_quads;
    let fx = fixture(cx, |_| {});
    let spec = cx.read(|cx| explorer_gpui::ui::theme::Tokens::get(cx).t.scrollbar());
    let hsla = explorer_gpui::ui::theme::hsla;
    let thumb_width = |cx: &mut TestAppContext, colour: explorer_gpui::domain::theme::Rgba| {
        let (quads, scale) = painted_quads(cx, fx.handle);
        quads
            .iter()
            .filter(|q| {
                common::paint::same(q.background.as_solid().unwrap_or_default(), hsla(colour))
                    && q.bounds.size.width.0 / scale <= 8.5
                    && q.bounds.size.height.0 / scale > 12.
            })
            .map(|q| q.bounds.size.width.0 / scale)
            .fold(None, |_: Option<f32>, w| Some(w))
    };
    let hover = |cx: &mut TestAppContext, at: Point<Pixels>| {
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
    // Away from the window's content: the resting thumb.
    hover(cx, point(px(2.), px(2.)));
    assert_eq!(thumb_width(cx, spec.rest_color), Some(spec.rest_width));
    assert_eq!(thumb_width(cx, spec.scroller_color), None);
    // Over a row, not near the bar.
    let row = find(cx, &fx, entry(&fx, "notes.txt")).expect("row");
    hover(cx, row.center());
    assert_eq!(
        thumb_width(cx, spec.scroller_color),
        Some(spec.scroller_width)
    );
    assert_eq!(thumb_width(cx, spec.rest_color), None);
    // On the thumb.
    let bar = find(cx, &fx, "details-vbar").expect("the bar");
    let thumb = {
        let (quads, scale) = painted_quads(cx, fx.handle);
        quads
            .iter()
            .find(|q| {
                common::paint::same(
                    q.background.as_solid().unwrap_or_default(),
                    hsla(spec.scroller_color),
                ) && q.bounds.size.width.0 / scale <= 8.5
                    && q.bounds.size.height.0 / scale > 12.
            })
            .map(|q| q.bounds.center())
            .map(|c| point(px(c.x.0 / scale), px(c.y.0 / scale)))
            .expect("the thumb")
    };
    assert!(bar.contains(&thumb));
    hover(cx, thumb);
    assert_eq!(thumb_width(cx, spec.hover_color), Some(spec.hover_width));
    // PIX-1213b: the pointer leaving the window from over the scroller (no
    // move follows) ends `:hover`, as the WebView's does: the resting thumb.
    hover(cx, row.center());
    assert_eq!(
        thumb_width(cx, spec.scroller_color),
        Some(spec.scroller_width)
    );
    mouse(
        cx,
        &fx,
        gpui_kit::MouseExitEvent {
            position: row.center(),
            pressed_button: None,
            modifiers: Modifiers::default(),
        }
        .to_platform_input(),
    );
    assert_eq!(thumb_width(cx, spec.rest_color), Some(spec.rest_width));
    assert_eq!(thumb_width(cx, spec.scroller_color), None);
    // PIX-4(b): a dialog opening from the keyboard over the list, the
    // pointer still on the row, takes `:hover` from the list as WebKit
    // re-evaluates it after layout: the list's thumb rests behind the
    // backdrop (crop-editor-narrow drew it widened in the accent).
    hover(cx, row.center());
    // A key leaves the pointer, and `:hover`, where they were.
    keys(cx, &fx, "down");
    assert_eq!(
        thumb_width(cx, spec.scroller_color),
        Some(spec.scroller_width)
    );
    keys(cx, &fx, "ctrl-shift-p");
    assert!(fx.ws.read_with(cx, |ws, _| ws.picker().is_some()));
    let strip = with_window(cx, &fx, |w, _| {
        w.within("details-vbar").find("scrollbar-strip").bounds()
    });
    let in_bar = |cx: &mut TestAppContext| {
        let (quads, scale) = painted_quads(cx, fx.handle);
        quads
            .iter()
            .filter(|q| {
                let c = q.bounds.center();
                strip.contains(&point(px(c.x.0 / scale), px(c.y.0 / scale)))
            })
            .filter_map(|q| q.background.as_solid())
            .collect::<Vec<_>>()
    };
    let painted = in_bar(cx);
    assert!(
        painted
            .iter()
            .any(|c| common::paint::same(*c, hsla(spec.rest_color))),
        "the resting thumb: {painted:?}"
    );
    assert!(!painted.iter().any(|c| {
        common::paint::same(*c, hsla(spec.scroller_color))
            || common::paint::same(*c, hsla(spec.hover_color))
    }));
}

/// `::-webkit-scrollbar` reserves its gutter: with the list overflowing,
/// rows stop short of the vertical bar, so a press at a row's right end
/// selects it instead of landing on the bar.
#[gpui_kit::test]
fn rows_stop_short_of_the_scrollbar(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    let bar = find(cx, &fx, "details-vbar").expect("the bar");
    let row = find(cx, &fx, entry(&fx, "notes.txt")).expect("row");
    let viewport = find(cx, &fx, "details-scroll").expect("the grid's viewport");
    assert!(
        viewport.right() <= bar.right() - px(8.),
        "the rows' viewport stops at the 8px gutter: {viewport:?}, bar {bar:?}"
    );
    // The row's visible right end (the grid may be wider than the pane).
    let at = point(row.right().min(viewport.right()) - px(2.), row.center().y);
    press(cx, &fx, at, MouseButton::Left);
    settle(cx, &fx);
    let selected = fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane()
            .read(cx)
            .state
            .selected_entries()
            .into_iter()
            .map(|(p, _)| p)
            .collect::<Vec<_>>()
    });
    assert_eq!(
        selected,
        [s(&fx.root.join("notes.txt"))],
        "the press reached the row"
    );
    // Tiles reserve the gutter inside their list too.
    cx.dispatch_action(
        fx.handle,
        explorer_gpui::ui::actions::Run::keys(
            explorer_gpui::domain::commands::CommandId::ViewTiles,
        ),
    );
    settle(cx, &fx);
    let bar = find(cx, &fx, "tiles-vbar").expect("the bar");
    let tile = find(cx, &fx, entry(&fx, "notes.txt")).expect("tile");
    assert!(tile.right() <= bar.right() - px(8.), "{tile:?} / {bar:?}");
}

/// PIX-4(k): the sticky header sits outside `.virtual-viewport`, so with the
/// rows overflowing (and the grid fitting the pane) its band runs on over
/// the vertical bar's gutter to the pane's edge, while the rows stop short
/// of the bar (details-hscroll-end, islands-narrow: the WebView's band ends
/// at x900, GPUI's stopped 11 device px short).
#[gpui_kit::test]
fn the_header_band_runs_over_the_rows_scrollbar_gutter(cx: &mut TestAppContext) {
    let fx = fixture(cx, |s| {
        s.column_visibility.date = false;
        s.column_visibility.kind = false;
        s.column_visibility.length = false;
    });
    let bar = find(cx, &fx, "details-vbar").expect("the bar");
    let grid = find(cx, &fx, "details-grid").expect("the grid");
    let scroller = find(cx, &fx, "details-scroll").expect("the scroller");
    assert!(grid.size.width <= scroller.size.width, "the grid fits");
    let header = find(cx, &fx, "details-header").expect("the header");
    let rows = find(cx, &fx, "details-rows-port").expect("the rows' port");
    let row = find(cx, &fx, entry(&fx, "notes.txt")).expect("row");
    assert!(
        header.right() >= bar.right() - px(0.5),
        "the header band reaches the pane's edge: {header:?}, bar {bar:?}"
    );
    assert!(
        rows.right() <= bar.right() - px(8.) && row.right() <= rows.right(),
        "rows stop at the 8px gutter: {rows:?} / {row:?}, bar {bar:?}"
    );
}

/// PS-35d: the rows' bar starts below the header, whose height is only
/// known once the header is laid out. When Compact changes that height, the
/// redraw that moves the bar must be scheduled after the frame (GPUI
/// ignores `refresh` mid-frame), or the bar stays where the old header
/// ended until something else redraws. The address bar is hidden: its
/// breadcrumbs' own after-frame redraw would otherwise hide the fault.
#[gpui_kit::test]
fn the_rows_bar_follows_a_header_height_change_without_another_redraw(cx: &mut TestAppContext) {
    let fx = fixture(cx, |s| s.show_address_bar = false);
    let bar = |cx: &mut TestAppContext| {
        with_window(cx, &fx, |w, _| {
            let header = w.find("details-header").bounds();
            let strip = w.within("details-vbar").find("scrollbar-strip").bounds();
            (strip.top() - header.top(), header.size.height)
        })
    };
    let before = bar(cx);
    cx.update(|cx| AppState::update_settings(cx, |s| s.compact = true));
    common::platform_frames(cx, fx.handle, 4);
    let shown = bar(cx);
    assert_ne!(shown.1, before.1, "Compact changed the header's height");
    settle(cx, &fx);
    assert_eq!(shown, bar(cx), "the bar is where a full redraw puts it");
}

// ── Column resize contract (`details-resize-contract.spec`) ────────────────

fn width_of(cx: &mut TestAppContext, fx: &Fixture, i: usize) -> f32 {
    fx.ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).column_width(i))
}

fn mouse(cx: &mut TestAppContext, fx: &Fixture, event: gpui_kit::PlatformInput) {
    with_window(cx, fx, |w, cx| {
        w.dispatch_event(event, cx);
    });
    settle(cx, fx);
}

fn down_at(at: Point<Pixels>) -> gpui_kit::PlatformInput {
    MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    }
    .to_platform_input()
}

fn move_to(at: Point<Pixels>) -> gpui_kit::PlatformInput {
    gpui_kit::MouseMoveEvent {
        position: at,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    }
    .to_platform_input()
}

fn up_at(at: Point<Pixels>) -> gpui_kit::PlatformInput {
    MouseUpEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::default(),
        click_count: 1,
    }
    .to_platform_input()
}

/// Presses separator `i` and drags it `dx` pixels, leaving the button down.
fn begin_drag(cx: &mut TestAppContext, fx: &Fixture, i: usize, dx: f32) -> Point<Pixels> {
    // GPUI starts a drag on the first pressed move and reports
    // `DragMoveEvent`s from the moves after it, so the drag takes steps.
    let at = find(cx, fx, id(format!("resize-{i}"))).unwrap().center();
    let hover = gpui_kit::MouseMoveEvent {
        position: at,
        pressed_button: None,
        modifiers: Modifiers::default(),
    };
    mouse(cx, fx, hover.to_platform_input());
    mouse(cx, fx, down_at(at));
    for step in 1..=4 {
        mouse(
            cx,
            fx,
            move_to(point(at.x + px(dx * step as f32 / 4.), at.y)),
        );
    }
    at
}

fn focus_separator(cx: &mut TestAppContext, fx: &Fixture, i: usize) {
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    with_window(cx, fx, |w, cx| {
        pane.update(cx, |p, cx| p.focus_column_separator(i, w, cx))
    });
    settle(cx, fx);
}

/// "column separators resize through keyboard without sorting or changing
/// selection": Right adds 10px, Home goes to the minimum, End to 4096; the
/// sort and the selection stay.
#[gpui_kit::test]
fn column_separators_resize_from_the_keyboard(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    keys(cx, &fx, "down");
    let selected = cursor(cx, &fx);
    let order = |cx: &mut TestAppContext| {
        fx.ws.read_with(cx, |ws, cx| {
            let p = ws.active_pane().read(cx);
            (0..5).map(|i| p.state.path_at(i)).collect::<Vec<_>>()
        })
    };
    let before = order(cx);
    let name_w = header(cx, &fx, "Name").unwrap().size.width;
    focus_separator(cx, &fx, 0);
    // `:focus-visible`: the keyed separator draws the 2px focus ring.
    let ring = find(cx, &fx, ("col-sep-ring", 0usize)).expect("keyboard ring");
    let strip = find(cx, &fx, id("resize-0")).unwrap();
    assert_eq!(ring, strip, "the ring is the strip's own outline");
    keys(cx, &fx, "right");
    assert_eq!(width_of(cx, &fx, 0), 310.);
    let cell = find(cx, &fx, "col-cell-0").unwrap();
    assert!(
        near(cell.size.width, px(310.), 0.5),
        "drawn: {cell:?} (was {name_w:?})"
    );
    assert_eq!(order(cx), before, "no sort");
    assert_eq!(cursor(cx, &fx), selected, "the selection stays");
    keys(cx, &fx, "left");
    assert_eq!(width_of(cx, &fx, 0), 300.);
    keys(cx, &fx, "home");
    assert_eq!(width_of(cx, &fx, 0), 150., "Name's minimum");
    focus_separator(cx, &fx, 1);
    assert!(
        find(cx, &fx, ("col-sep-ring", 0usize)).is_none(),
        "one ring"
    );
    assert!(find(cx, &fx, ("col-sep-ring", 1usize)).is_some());
    keys(cx, &fx, "end");
    assert_eq!(width_of(cx, &fx, 1), 4096.);
    keys(cx, &fx, "home");
    assert_eq!(width_of(cx, &fx, 1), 80.);
    assert_eq!(
        width_of(cx, &fx, 0),
        150.,
        "the other column kept its width"
    );
}

/// "blur retires the column drag before subsequent pointer input": once
/// the window loses focus, later pointer moves no longer resize.
#[gpui_kit::test]
fn a_lost_window_focus_retires_the_column_drag(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    let at = begin_drag(cx, &fx, 0, 30.);
    assert_eq!(width_of(cx, &fx, 0), 330.);
    assert!(
        find(cx, &fx, ("col-sep-ring", 0usize)).is_none(),
        "a pressed separator shows no keyboard ring"
    );
    gpui_kit::VisualTestContext::from_window(fx.handle, cx).deactivate_window();
    settle(cx, &fx);
    mouse(cx, &fx, move_to(point(at.x + px(80.), at.y)));
    mouse(cx, &fx, up_at(point(at.x + px(80.), at.y)));
    assert_eq!(width_of(cx, &fx, 0), 330.);
}

/// "hiding the dragged column retains only published work and retires
/// input": the width reached before hiding stays; moves after it do not
/// apply, and the other columns keep their widths.
#[gpui_kit::test]
fn hiding_the_dragged_column_keeps_what_it_reached(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    let at = begin_drag(cx, &fx, 1, 30.);
    assert_eq!(width_of(cx, &fx, 1), 210.);
    cx.dispatch_action(
        fx.handle,
        explorer_gpui::ui::menus::ToggleColumn(
            explorer_gpui::domain::details_columns::OptionalColumn::Date,
        ),
    );
    settle(cx, &fx);
    assert!(header(cx, &fx, "Date modified").is_none());
    mouse(cx, &fx, move_to(point(at.x + px(90.), at.y)));
    mouse(cx, &fx, up_at(point(at.x + px(90.), at.y)));
    cx.dispatch_action(
        fx.handle,
        explorer_gpui::ui::menus::ToggleColumn(
            explorer_gpui::domain::details_columns::OptionalColumn::Date,
        ),
    );
    settle(cx, &fx);
    assert_eq!(width_of(cx, &fx, 1), 210.);
    assert_eq!(width_of(cx, &fx, 2), 140.);
}

/// "keying another column retires the old draft before changing the key":
/// a key on Date's separator mid-drag of Name ends Name's drag.
#[gpui_kit::test]
fn keying_another_separator_retires_the_drag(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    let at = begin_drag(cx, &fx, 0, 30.);
    assert_eq!(width_of(cx, &fx, 0), 330.);
    focus_separator(cx, &fx, 1);
    keys(cx, &fx, "right");
    assert_eq!(width_of(cx, &fx, 1), 190.);
    mouse(cx, &fx, move_to(point(at.x + px(90.), at.y)));
    mouse(cx, &fx, up_at(point(at.x + px(90.), at.y)));
    assert_eq!(width_of(cx, &fx, 0), 330.);
    assert_eq!(width_of(cx, &fx, 1), 190.);
}

/// "unmounting Details retires a drag before a new view handles input":
/// switching to List mid-drag ends it, List takes clicks, and Details comes
/// back at its default widths (they are the mounted view's own) with its
/// separators still answering the keyboard.
#[gpui_kit::test]
fn leaving_details_retires_the_drag_and_its_widths(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    let at = begin_drag(cx, &fx, 0, 30.);
    assert_eq!(width_of(cx, &fx, 0), 330.);
    let view = |cx: &mut TestAppContext, id| {
        cx.dispatch_action(fx.handle, explorer_gpui::ui::actions::Run::keys(id));
        settle(cx, &fx);
    };
    view(cx, explorer_gpui::domain::commands::CommandId::ViewList);
    mouse(cx, &fx, move_to(point(at.x + px(90.), at.y)));
    mouse(cx, &fx, up_at(point(at.x + px(90.), at.y)));
    let notes = find(cx, &fx, entry(&fx, "notes.txt")).unwrap();
    press(cx, &fx, notes.center(), MouseButton::Left);
    assert_eq!(cursor(cx, &fx), Some(s(&fx.root.join("notes.txt"))));
    view(cx, explorer_gpui::domain::commands::CommandId::ViewDetails);
    assert_eq!(width_of(cx, &fx, 0), 300.);
    focus_separator(cx, &fx, 0);
    keys(cx, &fx, "right");
    assert_eq!(width_of(cx, &fx, 0), 310.);
}

/// Where the keyboard is: the separator whose ring is drawn (a keyboard
/// focused separator draws one), the list itself, or neither.
#[derive(Debug, Clone, PartialEq)]
enum Stop {
    /// A sidebar header or location (its keyboard ring drawn).
    SidebarItem,
    /// A title bar control or a crumb (its keyboard ring drawn).
    Control,
    /// A Details column's header button (its keyboard ring drawn).
    Header,
    Sidebar,
    Section,
    Nav(usize),
    Separator(usize),
    List,
    Elsewhere,
}

fn stop(cx: &mut TestAppContext, fx: &Fixture) -> Stop {
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    if with_window(cx, fx, |w, cx| {
        pane.read(cx).focus_handle_ref().is_focused(w)
    }) {
        return Stop::List;
    }
    if with_window(cx, fx, |w, cx| pane.read(cx).section_stop().is_focused(w)) {
        return Stop::Section;
    }
    let sidebar = fx.ws.read_with(cx, |ws, _| ws.sidebar_handle().clone());
    if with_window(cx, fx, |w, _| sidebar.is_focused(w)) {
        return Stop::Sidebar;
    }
    let ring_in = |cx: &mut TestAppContext, region: &'static str| {
        with_window(cx, fx, |w, _| {
            w.try_find(region)
                .is_some_and(|_| w.within(region).try_find("control-ring").is_some())
        })
    };
    if ring_in(cx, "sidebar-container") {
        return Stop::SidebarItem;
    }
    if ring_in(cx, "details-header") {
        return Stop::Header;
    }
    if find(cx, fx, "control-ring").is_some() {
        return Stop::Control;
    }
    let nav = (0..explorer_gpui::ui::pane::NAV_BUTTONS)
        .find(|i| with_window(cx, fx, |w, cx| pane.read(cx).nav_focus(*i).is_focused(w)));
    if let Some(i) = nav {
        return Stop::Nav(i);
    }
    (0..8)
        .find(|i| find(cx, fx, ("col-sep-ring", *i)).is_some())
        .map_or(Stop::Elsewhere, Stop::Separator)
}

/// The page's Tab order in a Details pane: the navigation bar's buttons
/// and crumbs, each sorting column's header button and separator, then the
/// rows (`NavigationBar.svelte`'s `.nav-btn`s and `.crumb`s;
/// `DetailsView.svelte`: `<button class="column-header">`, then
/// `role="separator" tabindex="0"`, then the grid or its focused row). Tab walks through them to the list
/// and Shift+Tab back, so the keyboard never stays among the separators,
/// and on the list the arrows move the cursor instead of resizing Name.
#[gpui_kit::test]
fn tab_walks_the_separators_and_reaches_the_rows(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    // Focus events reach an active window only, as a user's keys do.
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    keys(cx, &fx, "down");
    assert_eq!(stop(cx, &fx), Stop::List);
    let separators = (0..8)
        .take_while(|i| find(cx, &fx, id(format!("resize-{i}"))).is_some())
        .count();
    assert!(separators >= 2, "the header draws separators");
    let buttons: Vec<usize> = ["back", "forward", "up", "refresh"]
        .iter()
        .enumerate()
        .filter(|(_, b)| find(cx, &fx, id(**b)).is_some())
        .map(|(i, _)| i)
        .collect();
    assert!(!buttons.is_empty(), "the bar draws its buttons");
    // The sidebar's headers and locations, its resize handle and the
    // pane's section come first.
    let mut forward = Vec::new();
    for _ in 0..40 {
        keys(cx, &fx, "tab");
        forward.push(stop(cx, &fx));
        if forward.last() == Some(&Stop::List) {
            break;
        }
    }
    let items = forward.iter().filter(|s| **s == Stop::SidebarItem).count();
    assert!(items > 0, "the sidebar's stops: {forward:?}");
    // The title bar's controls come before the sidebar (macOS keeps its
    // native title bar, with no app controls to stop on).
    let chrome = forward.iter().take_while(|s| **s == Stop::Control).count();
    assert!(
        chrome > 0 || cfg!(target_os = "macos"),
        "the title bar's stops: {forward:?}"
    );
    // Type and Resolution are no buttons (`<div class="column-header">`).
    let sorts: Vec<bool> = (0..separators)
        .map(|i| {
            with_window(cx, &fx, |w, _| {
                let cell = SharedString::from(format!("col-cell-{i}"));
                let scoped = w.within(cell);
                scoped.try_find("col-Type").is_none() && scoped.try_find("col-Resolution").is_none()
            })
        })
        .collect();
    let mut want = vec![Stop::Control; chrome];
    want.extend(vec![Stop::SidebarItem; items]);
    want.extend([Stop::Sidebar, Stop::Section]);
    want.extend(buttons.iter().map(|i| Stop::Nav(*i)));
    // The root crumb (the fixture is home).
    want.push(Stop::Control);
    for (i, sorted) in sorts.iter().enumerate() {
        if *sorted {
            want.push(Stop::Header);
        }
        want.push(Stop::Separator(i));
    }
    want.push(Stop::List);
    let stops = want.len() - 1;
    assert_eq!(
        forward, want,
        "Tab: the bar, the headers and separators, then the rows"
    );

    let name_w = width_of(cx, &fx, 0);
    let at = cursor(cx, &fx);
    keys(cx, &fx, "down");
    assert_ne!(cursor(cx, &fx), at, "the list has the arrows");
    keys(cx, &fx, "right");
    assert_eq!(width_of(cx, &fx, 0), name_w, "Name was not resized");

    let mut back = Vec::new();
    for _ in 0..=stops {
        keys(cx, &fx, "shift-tab");
        back.push(stop(cx, &fx));
    }
    let mut want = forward.clone();
    want.pop();
    want.reverse();
    want.push(Stop::List);
    assert_eq!(back, want, "Shift+Tab: back through them to the rows");
}

/// A separator's ring is `:focus-visible`: Tab shows it, a pointer move
/// keeps it, and a pointer press hides it even when the separator keeps
/// focus; the next key brings it back.
#[gpui_kit::test]
fn the_separator_ring_follows_the_keyboard_not_the_pointer(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    keys(cx, &fx, "down");
    for _ in 0..40 {
        keys(cx, &fx, "tab");
        if stop(cx, &fx) == Stop::Separator(0) {
            break;
        }
    }
    assert_eq!(stop(cx, &fx), Stop::Separator(0));
    let ring = |cx: &mut TestAppContext| find(cx, &fx, ("col-sep-ring", 0usize)).is_some();
    let at = find(cx, &fx, id("resize-0")).unwrap().center();
    let list = list_bounds(cx, &fx).center();
    let hover = gpui_kit::MouseMoveEvent {
        position: list,
        pressed_button: None,
        modifiers: Modifiers::default(),
    };
    mouse(cx, &fx, hover.to_platform_input());
    assert!(ring(cx), "a pointer move keeps the ring");
    mouse(cx, &fx, down_at(at));
    mouse(cx, &fx, up_at(at));
    assert!(!ring(cx), "a pointer press hides it");
    let w = width_of(cx, &fx, 0);
    keys(cx, &fx, "right");
    assert_eq!(width_of(cx, &fx, 0), w + 10., "the separator kept focus");
    assert!(ring(cx), "a key brings the ring back");
}

/// The page's Tab order before a pane's bar (`+page.svelte`): the
/// sidebar's resize handle (`ResizeHandle.svelte`, after the sidebar's
/// views), then the pane's own `<section class="explorer-pane"
/// tabindex="0">`, which draws the keyboard ring and activates the pane,
/// then its buttons, separators and rows.
#[gpui_kit::test]
fn tab_reaches_the_sidebar_handle_and_the_pane_before_its_bar(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    keys(cx, &fx, "down");
    assert_eq!(stop(cx, &fx), Stop::List);
    let mut cycle = Vec::new();
    for _ in 0..40 {
        keys(cx, &fx, "tab");
        let at = stop(cx, &fx);
        if at == Stop::Section {
            assert!(
                find(cx, &fx, "pane-section-ring").is_some(),
                "the section's keyboard ring"
            );
        }
        let done = at == Stop::List;
        cycle.push(at);
        if done {
            break;
        }
    }
    assert_eq!(cycle.last(), Some(&Stop::List), "Tab came back: {cycle:?}");
    let sidebar = cycle.iter().position(|s| *s == Stop::Sidebar);
    let section = cycle.iter().position(|s| *s == Stop::Section);
    let first_nav = cycle.iter().position(|s| matches!(s, Stop::Nav(_)));
    assert!(
        sidebar.is_some() && sidebar < section && section < first_nav,
        "the sidebar handle, the pane, then its bar: {cycle:?}"
    );
    assert_eq!(
        section.map(|s| s + 1),
        first_nav,
        "the bar follows the pane: {cycle:?}"
    );
    assert!(
        !cycle.contains(&Stop::Elsewhere),
        "no stop outside these: {cycle:?}"
    );
    // Shift+Tab walks back through them.
    let mut back = Vec::new();
    for _ in 0..cycle.len() {
        keys(cx, &fx, "shift-tab");
        back.push(stop(cx, &fx));
    }
    let mut want: Vec<Stop> = cycle.iter().rev().skip(1).cloned().collect();
    want.push(Stop::List);
    assert_eq!(back, want, "Shift+Tab: the same stops backwards");
}

/// `9ce5e90bc`: a column's separator drag resizes it with the pointer and
/// never below the column's minimum (Name 150, the others 80).
#[gpui_kit::test]
fn a_column_drag_follows_the_pointer_and_stops_at_its_minimum(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    for (i, min) in [(0usize, 150.), (1, 80.)] {
        let before = width_of(cx, &fx, i);
        let at = find(cx, &fx, id(format!("resize-{i}"))).unwrap().center();
        with_window(cx, &fx, |w, cx| w.drag(at, point(at.x + px(40.), at.y), cx));
        settle(cx, &fx);
        assert!(
            (width_of(cx, &fx, i) - (before + 40.)).abs() <= 1.,
            "column {i} grows with the pointer"
        );
        let at = find(cx, &fx, id(format!("resize-{i}"))).unwrap().center();
        with_window(cx, &fx, |w, cx| {
            w.drag(at, point(at.x - px(2000.), at.y), cx)
        });
        settle(cx, &fx);
        assert_eq!(width_of(cx, &fx, i), min, "column {i} stops at its minimum");
    }
}

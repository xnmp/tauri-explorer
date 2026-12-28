//! Headless UI tests for Search in Files (Ctrl+Shift+F): the real
//! workspace over a temp directory, searched by `explorer-platform`'s
//! ripgrep content search on its own threads (so each test allows parking
//! and waits in real time). Assertions are on the listed rows, the footer,
//! what the launcher was asked to open, and the rows' painted bounds.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::content_search::ContentSearchView;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext,
    WindowBounds, WindowOptions,
};
use tempfile::TempDir;

type Launched = Arc<Mutex<Vec<(PathBuf, Option<u32>)>>>;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    launched: Launched,
}

/// root/project/{index.ts, main.py, many.txt (7 hits), Upper.txt}
fn fixture(cx: &mut TestAppContext) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("project")).unwrap();
    fs::write(
        root.join("project/index.ts"),
        "export function greet() {}\n",
    )
    .unwrap();
    fs::write(
        root.join("project/main.py"),
        "import os\ndef greet():\n    pass\n",
    )
    .unwrap();
    let many: String = (1..=7).map(|i| format!("greet number {i}\n")).collect();
    fs::write(root.join("project/many.txt"), many).unwrap();
    fs::write(root.join("project/Upper.txt"), "GREET LOUDLY\n").unwrap();
    let start = explorer_gpui::domain::wire::to_wire(&root);
    let launched: Launched = Arc::default();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        let log = launched.clone();
        state.launcher = Arc::new(move |p: &Path, line: Option<u32>| {
            log.lock().unwrap().push((p.to_path_buf(), line));
            Ok(())
        });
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
        launched,
    };
    settle(cx, &fx);
    // The search runs on the platform's threads and wakes this test.
    cx.executor().allow_parking();
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn press(cx: &mut TestAppContext, fx: &Fixture, key: &str) {
    cx.update_window(fx.handle, |_, w, cx| w.press(key, cx))
        .unwrap();
    settle(cx, fx);
}

fn type_text(cx: &mut TestAppContext, fx: &Fixture, text: &str) {
    cx.update_window(fx.handle, |_, w, cx| w.input(text, cx))
        .unwrap();
    settle(cx, fx);
}

fn dialog(cx: &mut TestAppContext, fx: &Fixture) -> Option<Entity<ContentSearchView>> {
    fx.ws.read_with(cx, |ws, _| ws.content_search())
}

fn read<R>(cx: &mut TestAppContext, fx: &Fixture, f: impl FnOnce(&ContentSearchView) -> R) -> R {
    let view = dialog(cx, fx).expect("the dialog is open");
    view.read_with(cx, |v, _| f(v))
}

fn rows(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    read(cx, fx, |v| {
        (0..v.rows().len())
            .filter_map(|i| v.row_text(i))
            // Relative paths use the host's separator.
            .map(|t| t.replace('\\', "/"))
            .collect()
    })
}

fn texts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible())
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

/// Settles until `done` holds, for up to 10 s of real time.
fn wait_for(
    cx: &mut TestAppContext,
    fx: &Fixture,
    what: &str,
    mut done: impl FnMut(&mut TestAppContext, &Fixture) -> bool,
) {
    for _ in 0..1000 {
        settle(cx, fx);
        if done(cx, fx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {what}");
}

/// Opens the dialog, types `query` and waits out the pause and the search.
fn search(cx: &mut TestAppContext, fx: &Fixture, query: &str) {
    if dialog(cx, fx).is_none() {
        keys(cx, fx, "ctrl-shift-f");
    }
    type_text(cx, fx, query);
    cx.executor().advance_clock(Duration::from_millis(250));
    wait_for(cx, fx, "the search", |cx, fx| !read(cx, fx, |v| v.loading));
}

/// `5ed3e1224`: a search with thousands of matching rows lists them all
/// but draws only those in view, so it never lags.
#[gpui_kit::test]
fn many_results_draw_only_the_rows_in_view(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let bulk = fx.root.join("project/bulk");
    fs::create_dir(&bulk).unwrap();
    for i in 0..600 {
        fs::write(bulk.join(format!("hit{i:03}.txt")), "needle here\n").unwrap();
    }
    search(cx, &fx, "needle");
    wait_for(cx, &fx, "every file", |cx, fx| {
        read(cx, fx, |v| v.rows().len()) >= 600
    });
    let drawn = cx
        .update_window(fx.handle, |_, w, cx| {
            w.render_frame(cx);
            (0..1200usize)
                .filter(|i| w.try_find(("content-search-row", *i)).is_some())
                .count()
        })
        .unwrap();
    assert!(drawn > 0 && drawn < 100, "{drawn} rows drawn");
}

#[gpui_kit::test]
fn typing_searches_file_contents_after_the_pause(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-f");
    assert!(
        dialog(cx, &fx).is_some(),
        "Ctrl+Shift+F opens Search in Files"
    );
    assert!(texts(cx, &fx).contains(&"Start typing to search in files".to_string()));
    type_text(cx, &fx, "greet");
    assert!(
        rows(cx, &fx).is_empty(),
        "nothing searches inside the pause"
    );
    cx.executor().advance_clock(Duration::from_millis(250));
    wait_for(cx, &fx, "the search", |cx, fx| !read(cx, fx, |v| v.loading));
    let rows = rows(cx, &fx);
    assert!(
        rows.contains(&"project/index.ts:1: export function greet() {}".into()),
        "{rows:?}"
    );
    assert!(
        rows.contains(&"project/main.py:2: def greet():".into()),
        "{rows:?}"
    );
    assert!(
        rows.contains(&"project/Upper.txt:1: GREET LOUDLY".into()),
        "case-insensitive"
    );
    assert_eq!(
        read(cx, &fx, |v| v.stats()).as_deref(),
        Some("10 matches in 4 files")
    );
    assert!(texts(cx, &fx).contains(&"10 matches in 4 files".to_string()));
}

/// Rows span the results list and share its left edge (polish rule).
#[gpui_kit::test]
fn result_rows_span_the_list(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    search(cx, &fx, "greet");
    let (container, rows) = cx
        .update_window(fx.handle, |_, w, _| {
            let container = w.find("content-search-results").bounds();
            let rows: Vec<_> = (0..8usize)
                .filter_map(|i| w.try_find(("content-search-row", i)).map(|e| e.bounds()))
                .collect();
            (container, rows)
        })
        .unwrap();
    assert!(rows.len() >= 3, "rows drawn: {}", rows.len());
    for row in &rows {
        // `VirtualList` has no side padding: the row (and its selection)
        // runs the results area's full width.
        assert!(
            (row.size.width - container.size.width).abs() <= px(1.),
            "row {row:?} spans {container:?}"
        );
        assert!(
            (row.left() - container.left()).abs() <= px(0.5),
            "full-bleed"
        );
        assert_eq!(row.origin.x, rows[0].origin.x, "rows line up");
    }
    // Files stream in any order; the first row of a file carries its
    // header, so it is taller than a further match of the same file.
    let continuation = read(cx, &fx, |v| {
        v.rows().iter().position(|r| {
            matches!(
                r,
                explorer_gpui::domain::content_search::Row::Match {
                    first_in_file: false,
                    ..
                }
            )
        })
    })
    .expect("many.txt has further matches");
    assert!(continuation < rows.len(), "drawn: {continuation}");
    assert!(
        rows[0].size.height > rows[continuation].size.height,
        "the first row carries its file header"
    );
}

fn results_height(cx: &mut TestAppContext, fx: &Fixture) -> f32 {
    cx.update_window(fx.handle, |_, w, _| {
        f32::from(w.find("content-search-results").bounds().size.height)
    })
    .unwrap()
}

/// `.results-container` holds a content-sized virtual list between its
/// 200px minimum and 500px maximum: a few results leave the dialog short.
#[gpui_kit::test]
fn the_results_area_fits_its_rows_between_200_and_500(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    search(cx, &fx, "LOUDLY");
    assert_eq!(rows(cx, &fx).len(), 1);
    assert_eq!(results_height(cx, &fx), 200.0, "one result: the minimum");

    // many.txt alone: its header row (54), four more matches and the
    // "more" row (30 each), inside the list's 4px top and bottom padding.
    keys(cx, &fx, &common::field_chord("ctrl-a"));
    press(cx, &fx, "backspace");
    search(cx, &fx, "greet number");
    assert_eq!(rows(cx, &fx).len(), 6, "{:?}", rows(cx, &fx));
    assert_eq!(results_height(cx, &fx), 54.0 + 5.0 * 30.0 + 8.0);

    keys(cx, &fx, &common::field_chord("ctrl-a"));
    press(cx, &fx, "backspace");
    search(cx, &fx, "e");
    assert!(rows(cx, &fx).len() > 12, "{}", rows(cx, &fx).len());
    // 500px, or less when the 80vh dialog cannot hold that (800px window:
    // 640px less the header, filter and footer).
    let tall = results_height(cx, &fx);
    assert!(
        (470.0..=500.0).contains(&tall),
        "many: as tall as allowed, {tall}"
    );
}

#[gpui_kit::test]
fn enter_opens_the_highlighted_match_at_its_line_and_closes(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    search(cx, &fx, "def greet");
    assert_eq!(rows(cx, &fx), ["project/main.py:2: def greet():"]);
    press(cx, &fx, "enter");
    wait_for(cx, &fx, "the launch", |_, fx| {
        !fx.launched.lock().unwrap().is_empty()
    });
    assert_eq!(
        *fx.launched.lock().unwrap(),
        [(fx.root.join("project/main.py"), Some(2))]
    );
    assert!(dialog(cx, &fx).is_none(), "the dialog closed");
}

#[gpui_kit::test]
fn arrows_move_the_highlight_and_wrap(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    search(cx, &fx, "def greet|export");
    // A literal query: no row matches the pipe pattern.
    assert!(rows(cx, &fx).is_empty());
    press(cx, &fx, "alt-r");
    wait_for(cx, &fx, "the regex search", |cx, fx| {
        rows(cx, fx).len() == 2
    });
    assert_eq!(read(cx, &fx, |v| v.selected()), 0);
    press(cx, &fx, "down");
    assert_eq!(read(cx, &fx, |v| v.selected()), 1);
    press(cx, &fx, "down");
    assert_eq!(read(cx, &fx, |v| v.selected()), 0, "wraps");
    press(cx, &fx, "up");
    assert_eq!(read(cx, &fx, |v| v.selected()), 1);
}

#[gpui_kit::test]
fn enter_reruns_a_changed_query_instead_of_opening_a_stale_result(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    search(cx, &fx, "greet");
    assert!(!rows(cx, &fx).is_empty());
    type_text(cx, &fx, "zzzz-nothing");
    press(cx, &fx, "enter");
    wait_for(cx, &fx, "the re-run", |cx, fx| {
        texts(cx, fx).contains(&"No matches found".to_string())
    });
    assert!(fx.launched.lock().unwrap().is_empty(), "nothing opened");
    assert!(dialog(cx, &fx).is_some(), "the dialog stays");
}

#[gpui_kit::test]
fn match_case_narrows_the_results(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    search(cx, &fx, "GREET");
    assert_eq!(
        read(cx, &fx, |v| v.stats()).as_deref(),
        Some("10 matches in 4 files")
    );
    press(cx, &fx, "alt-c");
    wait_for(cx, &fx, "the cased search", |cx, fx| {
        read(cx, fx, |v| !v.loading && v.options.case_sensitive)
    });
    assert_eq!(rows(cx, &fx), ["project/Upper.txt:1: GREET LOUDLY"]);
}

#[gpui_kit::test]
fn a_busy_file_collapses_behind_a_more_row_that_expands(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    search(cx, &fx, "number");
    let listed = rows(cx, &fx);
    assert_eq!(listed.len(), 6, "{listed:?}");
    assert_eq!(listed[5], "2 more matches...");
    for _ in 0..5 {
        press(cx, &fx, "down");
    }
    press(cx, &fx, "enter");
    let listed = rows(cx, &fx);
    assert_eq!(listed.len(), 7, "{listed:?}");
    assert!(listed[6].ends_with("greet number 7"));
    assert!(
        fx.launched.lock().unwrap().is_empty(),
        "expanding opens nothing"
    );
}

#[gpui_kit::test]
fn filenames_only_lists_one_row_per_file(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    search(cx, &fx, "greet");
    press(cx, &fx, "alt-f");
    let mut listed = rows(cx, &fx);
    listed.sort();
    assert_eq!(
        listed,
        [
            "project/Upper.txt (1)",
            "project/index.ts (1)",
            "project/main.py (1)",
            "project/many.txt (7)"
        ]
    );
    assert_eq!(
        read(cx, &fx, |v| v.stats()).as_deref(),
        Some("10 matches in 4 files")
    );
    press(cx, &fx, "alt-f");
    assert_eq!(rows(cx, &fx).len(), 3 + 5 + 1);
}

#[gpui_kit::test]
fn the_filter_narrows_received_results(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    search(cx, &fx, "greet");
    assert!(
        cx.update_window(fx.handle, |_, w, _| w
            .try_find("content-search-filter")
            .is_some())
            .unwrap(),
        "the filter field shows once files arrived"
    );
    cx.update_window(fx.handle, |_, w, cx| {
        let view = fx.ws.read(cx).content_search().unwrap();
        view.update(cx, |v, cx| v.set_filter("main", w, cx));
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(rows(cx, &fx), ["project/main.py:2: def greet():"]);
}

#[gpui_kit::test]
fn an_invalid_regex_reports_its_error(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-f");
    press(cx, &fx, "alt-r");
    search(cx, &fx, "(unclosed");
    let shown = texts(cx, &fx);
    assert!(
        shown
            .iter()
            .any(|t| t.starts_with("Invalid search pattern")),
        "{shown:?}"
    );
    assert!(!shown.contains(&"No matches found".to_string()));
}

#[gpui_kit::test]
fn escape_closes_and_stops_the_search(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-f");
    type_text(cx, &fx, "greet");
    press(cx, &fx, "escape");
    assert!(dialog(cx, &fx).is_none());
    // The pending pause died with the dialog: nothing runs afterwards.
    cx.executor().advance_clock(Duration::from_millis(250));
    settle(cx, &fx);
    assert!(dialog(cx, &fx).is_none());
}

/// `PX2-N14`: Search in Files opens `10vh` down (`Modal` `align="top"`
/// `topOffset="10vh"`), a viewport unit the WebView's CSS zoom scales too
/// (run `2026-12-11-013409`: y140 in a 1000px window at 140%, where the
/// shell drew y100), and its `.search-container` is 16px padding round the
/// `.search-btn`, its tallest item: 6+6 padding on a 13px CSS `normal`
/// line (27.7px), not the kit input's 32px box (the header was 4px taller
/// at 140%). Held to the layout invariants at each width and zoom.
#[gpui_kit::test]
fn search_in_files_opens_ten_zoomed_vh_down_with_a_button_tall_header(cx: &mut TestAppContext) {
    use common::layout::{self, Axis, Rect, Role};
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-f");
    assert!(dialog(cx, &fx).is_some());
    for zoom in [100f32, 140.] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        settle(cx, &fx);
        let scale = zoom / 100.;
        for (w, h) in [(1600f32, 1000f32), (900., 700.)] {
            gpui_kit::VisualTestContext::from_window(fx.handle, cx)
                .simulate_resize(size(px(w), px(h)));
            settle(cx, &fx);
            let context = format!("{w}x{h} at {zoom}%");
            let (card, header, go) = cx
                .update_window(fx.handle, |_, win, _| {
                    (
                        Rect::of(win.find("content-search").bounds()),
                        Rect::of(win.find("content-search-header").bounds()),
                        Rect::of(win.find("content-search-go").bounds()),
                    )
                })
                .unwrap();
            let top = h * 0.10 * scale;
            assert!(
                (card.y0 - top).abs() <= 1.,
                "{context}: the card's top {} is 10vh zoomed ({top})",
                card.y0
            );
            let line = 13. * 1.2109375;
            let want = (32. + 12. + line) * scale;
            assert!(
                (header.height() - want).abs() <= 2.,
                "{context}: the header is {} tall, CSS {want}",
                header.height()
            );
            assert!(
                (go.height() - (12. + line) * scale).abs() <= 1.5,
                "{context}: the Search button is {} tall",
                go.height()
            );
            let surface = cx
                .update_window(fx.handle, |_, win, _| {
                    layout::collect(
                        win,
                        "search in files header",
                        &["content-search-header"],
                        header,
                        Axis::Y,
                        |id| {
                            matches!(
                                id,
                                "content-search-case"
                                    | "content-search-regex"
                                    | "content-search-files-only"
                                    | "content-search-go"
                            )
                            .then_some(Role::Item)
                        },
                    )
                })
                .unwrap();
            layout::assert_clean(&surface, &context);
        }
    }
}

/// PIX-2(u) (placeholder-content-search): the footer's secondary fill
/// rounds with the card's bottom corners instead of squaring them (GPUI
/// does not clip children to a rounded card).
#[gpui_kit::test]
fn the_footer_follows_the_cards_rounded_corners(cx: &mut TestAppContext) {
    use common::paint::{painted_quads, same, top_paint, Paint};
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-f");
    let card = cx
        .update_window(fx.handle, |_, w, _| w.find("content-search").bounds())
        .unwrap();
    let t = cx.read(|cx| ui::theme::Tokens::get(cx).t);
    let footer = ui::theme::hsla(t.card_secondary.over(t.background));
    let (quads, scale) = painted_quads(cx, fx.handle);
    let footer_at = |x: f32, y: f32| {
        matches!(top_paint(&quads, scale, gpui_kit::point(x, y)),
            Some(Paint::Solid(c)) if same(c, footer))
    };
    let (l, r, b) = (
        f32::from(card.left()),
        f32::from(card.right()),
        f32::from(card.bottom()),
    );
    assert!(footer_at(l + 30., b - 6.), "the footer's fill");
    for (x, y) in [(l + 1.5, b - 1.5), (r - 1.5, b - 1.5)] {
        assert!(!footer_at(x, y), "the corner at {x},{y} is rounded off");
    }
}

fn highlighted(cx: &mut TestAppContext, fx: &Fixture) -> String {
    let at = read(cx, fx, |v| v.selected());
    rows(cx, fx)[at].clone()
}

fn finished(cx: &mut TestAppContext, fx: &Fixture) {
    wait_for(cx, fx, "the search", |cx, fx| !read(cx, fx, |v| v.loading));
}

fn opened(cx: &mut TestAppContext, fx: &Fixture, count: usize) {
    wait_for(cx, fx, "the launch", |_, fx| {
        fx.launched.lock().unwrap().len() == count
    });
}

/// #2498: the next result is Down and Enter away, and typing starts anew.
#[gpui_kit::test]
fn reopening_brings_back_the_last_search(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    search(cx, &fx, "greet");
    press(cx, &fx, "alt-c");
    finished(cx, &fx);
    press(cx, &fx, "alt-f");
    let listed = rows(cx, &fx);
    assert_eq!(listed.len(), 3, "{listed:?}");
    press(cx, &fx, "down");
    press(cx, &fx, "enter");
    opened(cx, &fx, 1);
    keys(cx, &fx, "ctrl-shift-f");
    // At once, while the search runs again.
    assert_eq!(rows(cx, &fx), listed);
    assert_eq!(highlighted(cx, &fx), listed[1]);
    finished(cx, &fx);
    assert_eq!(rows(cx, &fx), listed, "in the same order");
    press(cx, &fx, "down");
    press(cx, &fx, "enter");
    opened(cx, &fx, 2);
    let names: Vec<String> = (fx.launched.lock().unwrap().iter())
        .map(|(p, _)| p.file_name().unwrap().to_str().unwrap().to_string())
        .collect();
    for (row, name) in listed[1..].iter().zip(&names) {
        assert!(row.contains(name.as_str()), "{row}: {name}");
    }
    // The query is selected: what is typed replaces it.
    search(cx, &fx, "import");
    assert_eq!(rows(cx, &fx).len(), 1);
    assert!(rows(cx, &fx)[0].contains("main.py"));
}

/// What changed on disk since shows once the search has run again, and the
/// highlight keeps to its line meanwhile.
#[gpui_kit::test]
fn a_reopened_search_catches_up_without_moving_the_highlight(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    search(cx, &fx, "greet");
    let at = (rows(cx, &fx).iter()).position(|r| r.contains("number 3"));
    for _ in 0..at.expect("the row") {
        press(cx, &fx, "down");
    }
    let before = highlighted(cx, &fx);
    press(cx, &fx, "escape");
    for gone in ["index.ts", "main.py", "Upper.txt"] {
        fs::remove_file(fx.root.join("project").join(gone)).unwrap();
    }
    fs::write(fx.root.join("project/a-new.txt"), "greet\n").unwrap();
    keys(cx, &fx, "ctrl-shift-f");
    assert_eq!(highlighted(cx, &fx), before);
    finished(cx, &fx);
    assert_eq!(highlighted(cx, &fx), before);
    let now = rows(cx, &fx);
    assert!(!now.iter().any(|r| r.contains("index.ts")), "{now:?}");
    assert!(now.last().unwrap().contains("a-new.txt"), "{now:?}");
}

/// In another folder the query and options stay, and that folder is searched.
#[gpui_kit::test]
fn a_reopened_search_is_of_the_current_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::create_dir(fx.root.join("other")).unwrap();
    fs::write(fx.root.join("other/note.txt"), "GREET\ngreet\n").unwrap();
    search(cx, &fx, "greet");
    press(cx, &fx, "alt-c");
    finished(cx, &fx);
    press(cx, &fx, "escape");
    let other = explorer_gpui::domain::wire::to_wire(&fx.root.join("other"));
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&other, cx));
    settle(cx, &fx);
    keys(cx, &fx, "ctrl-shift-f");
    finished(cx, &fx);
    assert_eq!(rows(cx, &fx), ["note.txt:2: greet"]);
}

/// A result that cannot be opened says so.
#[gpui_kit::test]
fn a_result_that_fails_to_open_says_so(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| {
        let refuses = |_: &Path, _: Option<u32>| Err("gone".to_string());
        cx.global_mut::<AppState>().launcher = Arc::new(refuses);
    });
    search(cx, &fx, "def greet");
    press(cx, &fx, "enter");
    wait_for(cx, &fx, "the message", |cx, fx| {
        texts(cx, fx).contains(&"Could not open main.py".to_string())
    });
}

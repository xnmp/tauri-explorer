//! Layout invariants over the file-list panes (#2022): the checker in
//! `common/layout.rs` run across view modes, pane widths, zoom, the preview
//! pane, one and two panes, and folders of long names, many images, none,
//! and a deep nest. Per-item tests check one element in one configuration;
//! the bugs they missed (a Tiles grid wider than its pane at 150%) lived in
//! the configurations nobody wrote a test for.
//!
//! `LAYOUT_SWEEP=full` runs every configuration instead of the sample, each
//! window in one layout per group so every configuration meets every
//! layout across the four windows; `LAYOUT_SWEEP=all` crosses every
//! configuration with every layout in every window (four times as long).

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use common::layout::{self, Axis, Grid, Rect, Role, Rule, Span, Surface, Text};
use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::pane::PaneView;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext,
    WindowBounds, WindowOptions,
};
use tempfile::TempDir;

// ── The checker itself ─────────────────────────────────────────────────────

fn rules(s: &Surface) -> Vec<Rule> {
    layout::check(s).into_iter().map(|v| v.rule).collect()
}

fn surface() -> Surface {
    Surface::new("test", Rect::new(0., 0., 300., 400.), Axis::Y)
}

#[test]
fn the_checker_passes_a_clean_list_and_lets_rows_cut_at_the_scroll_edges() {
    let mut s = surface();
    for i in 0..15 {
        // The last row runs past the bottom: scrolled, not overflowing.
        let y = i as f32 * 30.0 - 10.0;
        s.node(
            &format!("row{i}"),
            Role::Item,
            Rect::new(0., y, 292., y + 30.),
            None,
        );
    }
    s.bars.push(Rect::new(292., 0., 300., 400.));
    assert_eq!(rules(&s), vec![]);
}

#[test]
fn the_checker_catches_sideways_overflow_overlap_and_the_gutter() {
    let mut s = surface();
    s.node("wide", Role::Item, Rect::new(-20., 0., 120., 30.), None);
    s.node("a", Role::Item, Rect::new(0., 40., 100., 70.), None);
    s.node("b", Role::Item, Rect::new(50., 60., 150., 90.), None);
    s.node(
        "under-bar",
        Role::Item,
        Rect::new(0., 100., 298., 130.),
        None,
    );
    s.bars.push(Rect::new(292., 0., 300., 400.));
    let found = rules(&s);
    assert!(found.contains(&Rule::Contained), "{found:?}");
    assert!(found.contains(&Rule::Overlap), "{found:?}");
    assert!(found.contains(&Rule::Gutter), "{found:?}");
    // The scroller's own frame holds its bar: not under it. Content as
    // tall as the frame, which the bar is not drawn inside of, is.
    let mut framed = surface();
    let frame = framed.node("frame", Role::Item, Rect::new(0., 0., 300., 400.), None);
    framed.bars.push(Rect::new(292., 0., 300., 400.));
    framed.bar_owners.push("frame".into());
    assert_eq!(rules(&framed), vec![]);
    framed.node(
        "tall",
        Role::Item,
        Rect::new(0., 0., 300., 400.),
        Some(frame),
    );
    assert_eq!(rules(&framed), vec![Rule::Gutter]);
    // Sideways scrolling (Details wider than its pane) allows the overflow.
    let mut wide = surface();
    wide.sideways = true;
    wide.node("wide", Role::Item, Rect::new(-20., 0., 520., 30.), None);
    assert_eq!(rules(&wide), vec![]);
}

#[test]
fn the_checker_holds_parts_and_text_to_their_item_and_items_to_their_container() {
    let mut s = surface();
    let tile = s.node("tile", Role::Item, Rect::new(10., 10., 110., 110.), None);
    s.node(
        "icon",
        Role::Part,
        Rect::new(90., 20., 130., 60.),
        Some(tile),
    );
    s.texts.push(Text {
        text: "a-very-long-name.png".into(),
        rect: Rect::new(10., 80., 160., 100.),
        owner: Some(tile),
    });
    let panel = s.node(
        "panel",
        Role::Container,
        Rect::new(0., 120., 200., 300.),
        None,
    );
    // Scrolled inside the panel: fine; past its side: not.
    s.node(
        "in",
        Role::Item,
        Rect::new(10., 100., 90., 180.),
        Some(panel),
    );
    s.node(
        "out",
        Role::Item,
        Rect::new(150., 200., 230., 280.),
        Some(panel),
    );
    let found = rules(&s);
    assert_eq!(
        found.iter().filter(|r| **r == Rule::Contained).count(),
        2,
        "{found:?}"
    );
    assert!(found.contains(&Rule::Text), "{found:?}");
    // The panel item scrolled under the grid tile is clipped to the panel.
    assert!(!found.contains(&Rule::Overlap), "{found:?}");
}

/// A label with no item of its own whose nearest node is a scroll port
/// (the List flow, the Details port) is still held to it: text painted
/// past the port is reported, on either axis (batch DV review: a blanket
/// skip let any overflow there through).
#[test]
fn the_checker_holds_a_label_to_the_scroll_port_it_sits_in() {
    let mut s = surface();
    let port = s.node("list-flow", Role::Clip, Rect::new(0., 0., 300., 200.), None);
    s.texts.push(Text {
        text: "inside".into(),
        rect: Rect::new(10., 10., 80., 30.),
        owner: Some(port),
    });
    assert!(!rules(&s).contains(&Rule::Text), "{:?}", rules(&s));
    s.texts.push(Text {
        text: "+8 more".into(),
        rect: Rect::new(280., 100., 340., 120.),
        owner: Some(port),
    });
    assert!(rules(&s).contains(&Rule::Text), "past the side");
    s.texts.pop();
    s.texts.push(Text {
        text: "below".into(),
        rect: Rect::new(10., 190., 80., 215.),
        owner: Some(port),
    });
    assert!(rules(&s).contains(&Rule::Text), "past the bottom");
}

#[test]
fn the_checker_holds_a_picture_inside_its_frame_on_both_axes() {
    let mut s = surface();
    let tile = s.node("tile", Role::Item, Rect::new(10., 10., 110., 130.), None);
    let frame = s.node(
        "tile-thumb-1",
        Role::Part,
        Rect::new(26., 20., 94., 88.),
        Some(tile),
    );
    // Cropped to the square: clean.
    s.node(
        "thumb-img-1",
        Role::Image,
        Rect::new(26., 20., 94., 88.),
        Some(frame),
    );
    assert_eq!(rules(&s), vec![]);
    // A portrait photo at its natural aspect runs down over the label,
    // though still inside its tile: caught.
    s.node(
        "thumb-img-2",
        Role::Image,
        Rect::new(26., 20., 94., 125.),
        Some(frame),
    );
    assert_eq!(rules(&s), vec![Rule::Image]);
}

#[test]
fn the_checker_wants_grid_tracks_equal_and_filling_and_rows_spanning() {
    let grid = |tiles: Vec<Rect>| Grid {
        name: "g".into(),
        left: 0.,
        right: 300.,
        pad: 8.,
        columns: 2,
        min_track: 100.,
        tiles,
    };
    let full = vec![
        Rect::new(8., 0., 147., 50.),
        Rect::new(153., 0., 292., 50.),
        Rect::new(8., 56., 147., 106.),
    ];
    let mut s = surface();
    s.grids.push(grid(full));
    assert_eq!(rules(&s), vec![]);
    // Fixed-width tiles that leave the right side empty, and too many.
    let mut s = surface();
    s.grids.push(grid(vec![
        Rect::new(8., 0., 108., 50.),
        Rect::new(114., 0., 214., 50.),
        Rect::new(220., 0., 320., 50.),
    ]));
    assert!(rules(&s).contains(&Rule::Grid));
    let mut s = surface();
    s.spans.push(Span {
        name: "rows".into(),
        x0: 0.,
        x1: 300.,
        rows: vec![Rect::new(0., 0., 300., 30.), Rect::new(0., 30., 180., 60.)],
    });
    assert_eq!(rules(&s), vec![Rule::Span]);
}

// ── Fixtures ───────────────────────────────────────────────────────────────

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

fn wire(p: &Path) -> String {
    explorer_gpui::domain::wire::to_wire(p)
}

fn png(path: &Path) {
    sized_png(path, 8, 8);
}

fn sized_png(path: &Path, w: u32, h: u32) {
    image::RgbImage::from_pixel(w, h, image::Rgb([120, 90, 200]))
        .save(path)
        .unwrap();
}

/// The folders the sweep lists, by name.
const FOLDERS: [&str; 4] = ["wallpapers", "long", "empty", "deep/a/b/c"];

/// root/{wallpapers/ (70 images with long hyphenated names, two folders of
/// images), long/ (names with no break, long words, spaces), empty/,
/// deep/a/b/c/d/e/ (a file at each level)}.
fn tree(root: &Path) {
    let wall = root.join("wallpapers");
    for album in ["albums", "autumn-river-everforest-collection"] {
        fs::create_dir_all(wall.join(album)).unwrap();
        for i in 0..14 {
            png(&wall
                .join(album)
                .join(format!("osaka-jade-rainy-hillside-{i}.png")));
        }
    }
    let names = [
        "autumn-river-everforest",
        "cyberpunk2077-night-city-skyline",
        "dark-mountain-glacier-sunrise",
        "japan2",
        "lagoon-boat-dock-tropical",
        "new-york-city-skyline-fog-dawn",
        "night-artwork-futuristic-tokyo-neon",
        "osaka-jade-rainy-hillside",
        "pastel-faulwetter",
        "river_4k",
        "scott-webb-ByAkuthzHPc-unsplash",
        "tokyo-night-shibuya-crossing-rain",
        "valdemar-fjord-norway",
        "zen_garden_maple_tree",
    ];
    for i in 0..70 {
        png(&wall.join(format!("{}-{i}.png", names[i % names.len()])));
    }
    // Portrait and panorama photos: their thumbnails must be cropped to
    // the square, never drawn at their own aspect (`Rule::Image`).
    sized_png(&wall.join("aa-portrait-phone.png"), 8, 20);
    sized_png(&wall.join("aa-panorama-wide.png"), 24, 6);
    let long = root.join("long");
    fs::create_dir_all(long.join(format!("{}-folder", "x".repeat(70)))).unwrap();
    fs::write(
        long.join(format!("{}-folder", "x".repeat(70)))
            .join("inside.txt"),
        "",
    )
    .unwrap();
    for (i, name) in [
        "a".repeat(120),
        "Quarterly Report Final Final v2 (copy) - reviewed by legal and finance.docx".into(),
        "unbreakable_name_with_no_spaces_or_hyphens_at_all_anywhere_in_it_whatsoever.tar.gz".into(),
        "short.txt".into(),
        "名前が長い日本語のファイル名前が長い日本語のファイル.md".into(),
    ]
    .iter()
    .enumerate()
    {
        fs::write(long.join(name), "x".repeat(i)).unwrap();
    }
    for i in 0..30 {
        fs::write(long.join(format!("filler-{i:02}.txt")), "").unwrap();
    }
    fs::create_dir_all(root.join("empty")).unwrap();
    let mut deep = root.join("deep");
    for level in ["a", "b", "c", "d", "e"] {
        deep = deep.join(level);
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join(format!("at-{level}.txt")), "").unwrap();
    }
}

fn fixture(cx: &mut TestAppContext, dual: bool, preview: bool) -> Fixture {
    static CACHE: std::sync::Once = std::sync::Once::new();
    CACHE.call_once(|| {
        std::env::set_var(
            "XDG_CACHE_HOME",
            Path::new(env!("CARGO_TARGET_TMPDIR")).join("xdg-cache-layout"),
        );
    });
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    // Two levels down, so Miller's ancestor columns list the fixture,
    // not the system's temp folder.
    let root = explorer_gpui::domain::wire::canonicalize(dir.path())
        .unwrap()
        .join("home")
        .join("me");
    fs::create_dir_all(&root).unwrap();
    tree(&root);
    let start = wire(&root.join("wallpapers"));
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        state.settings.show_preview_pane = preview;
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1400.), px(800.)),
            })),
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
    if dual {
        cx.dispatch_action(fx.handle, Run::keys(CommandId::ToggleDualPane));
        settle(cx, &fx);
    }
    // Panes start in the view the settings name.
    set_mode(cx, &fx, Mode::Details);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 2);
}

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

fn each_pane(
    cx: &mut TestAppContext,
    fx: &Fixture,
    f: impl Fn(&mut PaneView, &mut gpui_kit::Window, &mut gpui_kit::Context<PaneView>),
) {
    for pane in panes(cx, fx) {
        cx.update_window(fx.handle, |_, w, cx| pane.update(cx, |p, cx| f(p, w, cx)))
            .unwrap();
    }
}

fn surfaces(cx: &mut TestAppContext, fx: &Fixture) -> Vec<Surface> {
    let panes = panes(cx, fx);
    cx.update_window(fx.handle, |_, w, cx| {
        panes
            .iter()
            .map(|p| layout::pane_surface(w, p.read(cx), cx))
            .collect()
    })
    .unwrap()
}

fn pane_width(cx: &mut TestAppContext, fx: &Fixture) -> f32 {
    let Some(pane) = panes(cx, fx).into_iter().next() else {
        return 0.0;
    };
    let id = pane.read_with(cx, |p, _| p.id);
    let scope = format!("pane-{id}");
    cx.update_window(fx.handle, |_, w, _| {
        layout::observed(w, &scope)
            .into_iter()
            .find(|o| o.id() == scope)
            .map_or(0.0, |o| o.rect.width())
    })
    .unwrap()
}

/// Resizes the window so each pane's list is about `target` wide, then
/// settles (at least once).
fn size_panes(cx: &mut TestAppContext, fx: &Fixture, target: f32) -> f32 {
    let n = panes(cx, fx).len() as f32;
    let resize = |cx: &mut TestAppContext, width: f32| {
        cx.simulate_window_resize(fx.handle, size(px(width), px(800.)));
    };
    // The last frame's pane width at the current window width predicts the
    // window for the target; one correction absorbs minimum widths.
    let window = cx
        .update_window(fx.handle, |_, w, _| f32::from(w.bounds().size.width))
        .unwrap();
    let now = pane_width(cx, fx);
    let mut guess = (window + n * (target - now)).max(200.0);
    resize(cx, guess);
    settle(cx, fx);
    for _ in 0..2 {
        let now = pane_width(cx, fx);
        if (now - target).abs() <= 2.0 {
            return now;
        }
        guess = (guess + n * (target - now)).max(200.0);
        resize(cx, guess);
        settle(cx, fx);
    }
    pane_width(cx, fx)
}

// ── Regressions the sweep found ────────────────────────────────────────────

fn check_all(cx: &mut TestAppContext, fx: &Fixture, context: &str) {
    for s in surfaces(cx, fx) {
        layout::assert_clean(&s, context);
    }
}

/// Checks `mode` in the wallpaper folder at each zoom and pane width.
fn check_mode(cx: &mut TestAppContext, mode: Mode, peek: bool, zooms: &[u32], widths: &[f32]) {
    let fx = fixture(cx, false, false);
    set_mode(cx, &fx, mode);
    set_peek(cx, &fx, peek);
    settle(cx, &fx);
    for &zoom in zooms {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        for &width in widths {
            let got = size_panes(cx, &fx, width);
            check_all(
                cx,
                &fx,
                &format!("{mode:?}, peek {peek}, zoom {zoom}%, pane {got:.0}px"),
            );
        }
    }
}

/// The user's report: a narrow pane of a wallpaper folder in Tiles drew a
/// grid wider than the pane, tiles cut off mid-label. The column count
/// ignored zoom and the scrollbar, and tiles kept a fixed width instead of
/// sharing the row (`repeat(n, minmax(0, 1fr))`).
#[gpui_kit::test]
fn tiles_fit_a_narrow_pane_at_every_zoom(cx: &mut TestAppContext) {
    check_mode(
        cx,
        Mode::Tiles,
        false,
        &[100, 150, 125, 200, 50],
        &[250., 280., 300., 360., 480.],
    );
}

/// A folder's caret sits on its icon's corner however wide the tile is
/// (`left: calc(50% + icon / 2 - 14px)`).
#[gpui_kit::test]
fn a_stretched_tile_keeps_its_caret_on_the_icon(cx: &mut TestAppContext) {
    let fx = fixture(cx, false, false);
    set_mode(cx, &fx, Mode::Tiles);
    for (zoom, width) in [(100, 300.), (150, 700.), (100, 1000.)] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        size_panes(cx, &fx, width);
        let albums = wire(&fx.root.join("wallpapers").join("albums"));
        let (icon, caret) = cx
            .update_window(fx.handle, |_, w, _| {
                let at = |id: String| {
                    layout::observed(w, &id)
                        .into_iter()
                        .find(|o| o.id() == id)
                        .map(|o| o.rect)
                };
                (
                    at(format!("ghost-{albums}")).or_else(|| at(format!("icon-{albums}"))),
                    at(format!("caret-{albums}")),
                )
            })
            .unwrap();
        let (icon, caret) = (icon.expect("icon"), caret.expect("caret"));
        let scale = zoom as f32 / 100.0;
        assert!(
            (caret.x0 - (icon.x1 - 14.0 * scale)).abs() <= 1.0,
            "zoom {zoom}, pane {width}: caret {caret:?} icon {icon:?}"
        );
    }
}

/// List's column flow at 150% laid out as many rows as the unzoomed height
/// holds, so the last rows ran out of the pane, and it ignored the
/// horizontal scrollbar's strip.
#[gpui_kit::test]
fn list_columns_fit_the_pane_height_at_every_zoom(cx: &mut TestAppContext) {
    check_mode(cx, Mode::List, false, &[150, 200, 50, 100], &[280., 640.]);
    check_mode(cx, Mode::List, true, &[150, 100], &[280.]);
}

/// The column flow scrolls sideways; its rows must stay clear of the
/// horizontal bar's strip at every height: over one slot's worth of window
/// heights, the slack under the last row runs from none to a whole slot.
#[gpui_kit::test]
fn list_rows_stop_above_the_horizontal_scrollbar(cx: &mut TestAppContext) {
    let fx = fixture(cx, false, false);
    set_mode(cx, &fx, Mode::List);
    for zoom in [100, 150] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        size_panes(cx, &fx, 300.);
        let width = cx
            .update_window(fx.handle, |_, w, _| f32::from(w.bounds().size.width))
            .unwrap();
        for height in (760..800).step_by(3) {
            cx.simulate_window_resize(fx.handle, size(px(width), px(height as f32)));
            settle(cx, &fx);
            check_all(
                cx,
                &fx,
                &format!("List, zoom {zoom}%, window height {height}"),
            );
        }
    }
}

/// Tiles with Folder Peek panels mixed window and design pixels (and left
/// the tile's underline out of its height), so at any zoom but 100% rows
/// overlapped.
#[gpui_kit::test]
fn tile_panels_lay_out_without_overlap_at_every_zoom(cx: &mut TestAppContext) {
    check_mode(cx, Mode::Tiles, true, &[50, 150, 100], &[280., 900.]);
}

/// Details wider than its pane: the last visible rows painted under the
/// horizontal scrollbar.
#[gpui_kit::test]
fn details_rows_stop_above_the_sideways_scrollbar(cx: &mut TestAppContext) {
    check_mode(cx, Mode::Details, false, &[100, 150], &[280., 480.]);
}

// ── The sweep ──────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Details,
    List,
    Tiles,
    /// Details with two Miller columns beside it.
    Miller,
}

const MODES: [Mode; 4] = [Mode::Details, Mode::List, Mode::Tiles, Mode::Miller];
const WIDTHS: [f32; 7] = [280., 360., 480., 640., 900., 1280., 1920.];
const ZOOMS: [u32; 3] = [100, 150, 50];
/// Every built-in layout theme (`domain::layout::LayoutCatalog`).
const LAYOUTS: &[&str] = &[
    "default",
    "floating-islands",
    "hairline-ledger",
    "soft-cards",
];

// ── The rename box (batch RN) ─────────────────────────────────────────────

/// The rename box open over `name` in the single pane, as last drawn: the
/// box, the part of it that shows (its list clips it), where its text
/// starts, and its drawn lines.
struct RenameBox {
    rect: Rect,
    shown: Rect,
    text_start: Option<Rect>,
    lines: Vec<String>,
    /// Each drawn line's first glyph, as the editor laid it out.
    rows: Vec<Rect>,
    list: Rect,
}

fn rename_box(cx: &mut TestAppContext, fx: &Fixture) -> RenameBox {
    let pane = panes(cx, fx).remove(0);
    let id = pane.read_with(cx, |p, _| p.id);
    let scope = format!("pane-{id}");
    cx.update_window(fx.handle, |_, w, cx| {
        let seen = layout::observed(w, &scope);
        let rect = |id: &str| seen.iter().find(|o| o.id() == id).map(|o| o.rect);
        let p = pane.read(cx);
        let edit = rect("rename-editor").expect("the rename box is drawn");
        let clip = p.rename_box_clip().map(Rect::of).expect("painted");
        let lines = p.edit_lines(cx).expect("open");
        let mut start = 0;
        let rows = lines
            .iter()
            .filter_map(|l| {
                let first = l.chars().next().map_or(0, char::len_utf8);
                let r = p.edit_range_bounds(start..start + first, cx).map(Rect::of);
                start += l.len();
                r
            })
            .collect();
        RenameBox {
            rect: edit,
            shown: edit.intersect(&clip).expect("some of it shows"),
            text_start: p.edit_text_start(cx).map(Rect::of),
            lines,
            rows,
            list: rect(&scope).expect("the list"),
        }
    })
    .unwrap()
}

/// RN: the rename box in Details, List and Tiles at pane widths from 360px
/// to 1920px, 50/100/150% zoom, over a short, a long and a 200-character
/// name. Tiles: 64-200px wide, kept 8px inside the pane, exactly as tall
/// as its wrapped lines. Details and List: one 21.75px line, 32-340px,
/// what shows of it inside the list, its text inside it. Either way the
/// rows and tiles under it keep their invariants.
#[gpui_kit::test]
fn the_rename_box_holds_its_invariants(cx: &mut TestAppContext) {
    use explorer_gpui::domain::naming;
    let fx = fixture(cx, false, false);
    let dir = fx.root.join("rename");
    fs::create_dir_all(&dir).unwrap();
    let long = "Quarterly Report Final v2 (copy) - reviewed by legal and finance.docx";
    let huge = format!("{}.png", "wide-".repeat(39));
    assert_eq!(huge.chars().count(), 199);
    let huge = format!("W{huge}");
    let names = ["a.md", long, huge.as_str()];
    for n in names {
        fs::write(dir.join(n), "").unwrap();
    }
    let target = wire(&dir);
    each_pane(cx, &fx, |p, _, cx| p.navigate(&target, cx));
    settle(cx, &fx);
    let widths: &[f32] = match sweep() {
        Sweep::Sample => &[360., 900., 1920.],
        _ => &[360., 480., 640., 900., 1280., 1920.],
    };
    let mut checks = 0;
    for mode in [Mode::Details, Mode::List, Mode::Tiles] {
        set_mode(cx, &fx, mode);
        settle(cx, &fx);
        for zoom in [50u32, 100, 150] {
            cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
            let z = zoom as f32 / 100.;
            for &width in widths {
                let got = size_panes(cx, &fx, width);
                for name in names {
                    let path = wire(&dir.join(name));
                    each_pane(cx, &fx, |p, w, cx| {
                        p.state.selection.select_only(path.clone());
                        p.state.selection.set_cursor(path.clone());
                        p.run(CommandId::Rename, w, cx);
                    });
                    settle(cx, &fx);
                    let tag = format!(
                        "{mode:?}, zoom {zoom}%, pane {got:.0}px, {}",
                        name.chars().take(24).collect::<String>()
                    );
                    let b = rename_box(cx, &fx);
                    assert_eq!(b.lines.concat(), name, "{tag}: the draft");
                    let mut s = Surface::new(format!("rename box ({tag})"), b.list, Axis::Y);
                    let item = if mode == Mode::Tiles {
                        let w = b.rect.width();
                        assert!(
                            w >= naming::RENAME_TILE_MIN * z - 1.0
                                && w <= naming::RENAME_TILE_MAX * z + 1.0,
                            "{tag}: 64-200px: {:?}",
                            b.rect
                        );
                        // `.tile-rename`: 13px * 1.4 lines, 2px padding and a
                        // 1px edge above and below; WebKit rounds its
                        // `scrollHeight` to a whole CSS px (one more above
                        // 100%), and each drawn edge rounds.
                        let n = b.lines.len() as f32;
                        let tall = (n * 18.2 + 6.0) * z;
                        assert!(
                            b.rect.height() >= tall - 1.0 && b.rect.height() <= tall + z + 1.5,
                            "{tag}: as tall as its {} lines: {:?}",
                            b.lines.len(),
                            b.rect
                        );
                        // Every laid-out line inside the box, its edge clear.
                        assert_eq!(b.rows.len(), b.lines.len(), "{tag}: every line laid out");
                        let edge = (z).round().max(1.0);
                        for (i, r) in b.rows.iter().enumerate() {
                            assert!(
                                r.y0 >= b.rect.y0 + edge - 0.01 && r.y1 <= b.rect.y1 - edge + 0.01,
                                "{tag}: line {i} {r:?} inside the edge of {:?}",
                                b.rect
                            );
                        }
                        // `autoSizeRename`'s nudge: 8px inside the pane.
                        s.content =
                            Rect::new(b.list.x0 + 8.0, b.list.y0, b.list.x1 - 8.0, b.list.y1);
                        s.node("rename-editor", Role::Item, b.rect, None)
                    } else {
                        // Each edge and line rounds to device px.
                        assert!(
                            (b.rect.height() - naming::RENAME_BOX_HEIGHT * z).abs() <= 1.5,
                            "{tag}: one line: {:?}",
                            b.rect
                        );
                        assert!(
                            b.rect.width() <= 340. * z + 1.0 && b.rect.width() >= 32. * z - 1.0,
                            "{tag}: 32-340px: {:?}",
                            b.rect
                        );
                        s.node("rename-editor", Role::Item, b.shown, None)
                    };
                    if let Some(t) = b.text_start {
                        // Its first character, inside the box (a long
                        // draft in one line scrolls to its caret).
                        if t.x0 >= b.rect.x0 {
                            s.node("rename-text", Role::Part, t, Some(item));
                        }
                    }
                    layout::assert_clean(&s, &tag);
                    for pane_surface in surfaces(cx, &fx) {
                        layout::assert_clean(&pane_surface, &tag);
                    }
                    checks += 1;
                    cx.simulate_keystrokes(fx.handle, "escape");
                    settle(cx, &fx);
                }
            }
        }
    }
    eprintln!("rename sweep: {checks} configurations");
}

/// Switches every pane's view (no settle).
fn set_mode(cx: &mut TestAppContext, fx: &Fixture, mode: Mode) {
    let layers = u8::from(mode == Mode::Miller) * 2;
    cx.update(|cx| AppState::update_settings(cx, |s| s.set_miller_layers(layers as i64)));
    let view = match mode {
        Mode::Details | Mode::Miller => CommandId::ViewDetails,
        Mode::List => CommandId::ViewList,
        Mode::Tiles => CommandId::ViewTiles,
    };
    each_pane(cx, fx, move |p, w, cx| p.run(view, w, cx));
}

/// Opens the first folder listed (Folder Peek), or closes every peek
/// (no settle: its listing loads on the next).
fn set_peek(cx: &mut TestAppContext, fx: &Fixture, open: bool) {
    each_pane(cx, fx, move |p, _, cx| {
        if !open {
            p.state.collapse_all_peeks();
            cx.notify();
            return;
        }
        let folder = (0..p.state.len())
            .find(|&i| p.state.row(i).is_some_and(|r| r.is_dir()))
            .map(|i| p.state.path_at(i));
        if let Some(folder) = folder {
            if !p.state.is_expanded(&folder) {
                p.toggle_peek(&folder, cx);
            }
        }
    });
}

/// One configuration of the sweep.
#[derive(Clone, Copy, Debug)]
struct Case {
    /// The layout theme (`settings.layoutTheme`, #2022): its gaps, insets
    /// and island borders change every pane's box.
    layout: &'static str,
    folder: usize,
    zoom: u32,
    mode: Mode,
    peek: bool,
    width: f32,
    /// The Tiles size (`thumbnailSize`, or a folder's own Icon Size, which
    /// lays out the same): every size changes the tile tracks.
    tiles: explorer_gpui::domain::thumbnails::ThumbnailSize,
    /// List with Folder Peek off: the classic row-major List at this column
    /// count (`listViewColumns`, 0 is Auto); `None` keeps Folder Peek's
    /// column flow.
    classic: Option<usize>,
}

/// The classic List's column counts the sweep rotates through, with the
/// flow (`None`).
const LIST_STYLES: [Option<usize>; 5] = [None, Some(0), Some(1), Some(2), Some(3)];

/// The sweep's average wall-time budget per configuration, several times a
/// healthy run's (0.03-0.07 s in a debug build) so a loaded machine passes.
const CASE_BUDGET_SECS: f32 = 0.25;

/// How much of the matrix a run takes (`LAYOUT_SWEEP`).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Sweep {
    Sample,
    Full,
    All,
}

fn sweep() -> Sweep {
    match std::env::var("LAYOUT_SWEEP").as_deref() {
        Ok("full") => Sweep::Full,
        Ok("all") => Sweep::All,
        _ => Sweep::Sample,
    }
}

/// The configurations for one window: every one for the wallpaper folder
/// in a single pane without the preview; elsewhere one width per (folder,
/// zoom, mode, peek), rotating, so every width meets every mode, zoom and
/// folder across the windows. The layout theme rotates per group the same
/// way; the windows' groups start 3 apart, so across the four windows a
/// group's configurations meet every layout once. `Sweep::Full` takes every
/// width, `Sweep::All` every width in every layout.
fn cases(sweep: Sweep, window: usize, core: bool) -> Vec<Case> {
    let mut out = Vec::new();
    let mut group = window * 3;
    for folder in 0..FOLDERS.len() {
        for zoom in ZOOMS {
            for mode in MODES {
                for peek in [false, true] {
                    group += 1;
                    let rotated = [LAYOUTS[group % LAYOUTS.len()]];
                    let layouts: &[&'static str] = if sweep == Sweep::All {
                        LAYOUTS
                    } else {
                        &rotated
                    };
                    for (w, &width) in WIDTHS.iter().enumerate() {
                        let every = sweep != Sweep::Sample || (core && folder == 0);
                        if !(every || w == group % WIDTHS.len()) {
                            continue;
                        }
                        // Tile sizes and List styles rotate with the group,
                        // like the layouts: every width meets each of them.
                        let tiles =
                            explorer_gpui::domain::thumbnails::ThumbnailSize::ALL[(group + w) % 4];
                        let classic = match mode {
                            Mode::List => LIST_STYLES[(group + w) % LIST_STYLES.len()],
                            _ => None,
                        };
                        for &layout in layouts {
                            out.push(Case {
                                layout,
                                folder,
                                zoom,
                                mode,
                                peek,
                                width,
                                tiles,
                                classic,
                            });
                        }
                    }
                }
            }
        }
    }
    out
}

/// Every pane of the window after `case` is applied, checked: the
/// violations as `(category, detail)`.
fn run_case(
    cx: &mut TestAppContext,
    fx: &Fixture,
    case: Case,
    prev: Option<Case>,
    label: &str,
) -> Vec<(String, String)> {
    let changed = |f: fn(&Case) -> String| prev.is_none_or(|p| f(&p) != f(&case));
    if changed(|c| c.layout.to_string()) {
        cx.update(|cx| AppState::update_settings(cx, |s| s.layout_theme = case.layout.into()));
    }
    if changed(|c| c.folder.to_string()) {
        let target = wire(&fx.root.join(FOLDERS[case.folder]));
        each_pane(cx, fx, |p, _, cx| p.navigate(&target, cx));
        settle(cx, fx);
    }
    if changed(|c| c.zoom.to_string()) {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = case.zoom as f64));
    }
    if changed(|c| format!("{:?}", c.tiles)) {
        let size = case.tiles.as_str();
        cx.update(|cx| AppState::update_settings(cx, |s| s.thumbnail_size = size.into()));
    }
    if changed(|c| format!("{:?}", c.classic)) {
        let classic = case.classic;
        cx.update(|cx| {
            AppState::update_settings(cx, |s| {
                s.folder_peek = classic.is_none();
                s.list_view_columns = classic.unwrap_or(0);
            })
        });
    }
    let mode_changed = changed(|c| format!("{:?}", c.mode));
    if mode_changed {
        set_mode(cx, fx, case.mode);
    }
    if mode_changed || changed(|c| c.peek.to_string()) || changed(|c| c.folder.to_string()) {
        set_peek(cx, fx, case.peek);
    }
    let got = size_panes(cx, fx, case.width);
    let style = match (case.mode, case.classic) {
        (Mode::Tiles, _) => format!(" ({:?} tiles)", case.tiles),
        (Mode::List, Some(n)) => format!(" (classic, {n} columns)"),
        _ => String::new(),
    };
    let context = format!(
        "{}, {:?}{}{style}, {}, zoom {}%, pane {got:.0}px{label}",
        case.layout,
        case.mode,
        if case.peek { " + peek" } else { "" },
        FOLDERS[case.folder],
        case.zoom,
    );
    let mut out = Vec::new();
    for s in surfaces(cx, fx) {
        if std::env::var("LAYOUT_TRACE").is_ok() {
            let count = |role| s.nodes.iter().filter(|n| n.role == role).count();
            eprintln!(
                "{context}: {} items, {} containers, {} parts, {} owned texts, gutter {:?}, sideways {}",
                count(Role::Item),
                count(Role::Container),
                count(Role::Part),
                s.texts.iter().filter(|t| t.owner.is_some()).count(),
                s.bars,
                s.sideways,
            );
        }
        for v in layout::check(&s) {
            let category = format!(
                "{:?}{} / {:?}",
                case.mode,
                if case.peek { "+peek" } else { "" },
                v.rule
            );
            out.push((category, format!("{context} [{}]: {}", s.name, v.detail)));
        }
    }
    out
}

/// Every sweep but the sample runs every configuration; `full` puts each in
/// every layout across the four windows (each window's groups start three
/// apart, so a group's layouts differ by window), `all` in every window.
#[test]
fn the_full_sweep_meets_every_layout_in_every_configuration() {
    for (sweep, per_window) in [(Sweep::Full, 1), (Sweep::All, LAYOUTS.len())] {
        let mut seen = std::collections::HashMap::<String, Vec<&str>>::new();
        for window in 0..4 {
            for c in cases(sweep, window, window == 0) {
                let config = format!(
                    "{} {} {:?} {} {}",
                    c.folder, c.zoom, c.mode, c.peek, c.width
                );
                seen.entry(config).or_default().push(c.layout);
            }
        }
        let configs = FOLDERS.len() * ZOOMS.len() * MODES.len() * 2 * WIDTHS.len();
        assert_eq!(seen.len(), configs, "{sweep:?}");
        for (config, mut layouts) in seen {
            assert_eq!(layouts.len(), 4 * per_window, "{sweep:?} {config}");
            layouts.sort();
            layouts.dedup();
            assert_eq!(
                layouts.len(),
                LAYOUTS.len(),
                "{sweep:?} {config}: {layouts:?}"
            );
        }
    }
}

#[gpui_kit::test]
fn every_pane_layout_holds_its_invariants(cx: &mut TestAppContext) {
    let started = Instant::now();
    let mut found: Vec<(String, String)> = Vec::new();
    let mut checks = 0usize;
    let windows = [(false, false), (true, false), (false, true), (true, true)];
    for (w, (dual, preview)) in windows.into_iter().enumerate() {
        let fx = fixture(cx, dual, preview);
        let label = format!(
            "{}{}",
            if dual { ", dual" } else { "" },
            if preview { ", preview" } else { "" }
        );
        let mut prev = None;
        for case in cases(sweep(), w, !dual && !preview) {
            checks += 1;
            found.extend(run_case(cx, &fx, case, prev, &label));
            prev = Some(case);
        }
        // A finished window would still repaint on every later case's
        // layout change (a global setting), four windows' rasters a case.
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
        cx.run_until_parked();
    }
    let took = started.elapsed().as_secs_f32();
    eprintln!("layout sweep: {checks} configurations in {took:.1}s");
    // A configuration costs a few hundredths of a second; one that paints
    // a raster per pixel at each window size (#2022's seam and body, 1 s
    // a configuration in Floating Islands) blows the budget long before
    // anyone notices the sweep "hanging".
    let budget = checks as f32 * CASE_BUDGET_SECS;
    if found.is_empty() {
        assert!(
            took <= budget,
            "the sweep took {took:.0}s for {checks} configurations, over its {budget:.0}s budget"
        );
        return;
    }
    // One example per kind of break, with how often it happened.
    let mut kinds: Vec<(String, usize, String)> = Vec::new();
    for (category, detail) in &found {
        match kinds.iter_mut().find(|(c, _, _)| c == category) {
            Some(k) => k.1 += 1,
            None => kinds.push((category.clone(), 1, detail.clone())),
        }
    }
    if let Ok(path) = std::env::var("LAYOUT_DUMP") {
        let all: Vec<String> = found.iter().map(|(c, d)| format!("{c}: {d}")).collect();
        fs::write(path, all.join("\n")).unwrap();
    }
    panic!(
        "{} layout violations, {} kinds:\n{}",
        found.len(),
        kinds.len(),
        kinds
            .iter()
            .map(|(c, n, d)| format!("- {c} ×{n}\n    e.g. {d}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

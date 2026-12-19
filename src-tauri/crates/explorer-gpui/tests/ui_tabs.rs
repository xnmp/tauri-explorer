//! Headless tests for the window tab strip: Chrome-style sizing, overflow
//! scrolling with New tab and tab search always reachable, tab search, and
//! drag-reorder (`tab-overflow.spec.ts`, `window-tab-drag-polish.spec.ts`,
//! `window-tab-drag-lifetime.spec.ts`). The custom title bar is off macOS.
#![cfg(not(target_os = "macos"))]

mod common;

use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use common::paint::{f32_bounds, paint_at, pixels, same, top_paint, Paint};
use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::theme::Tokens;
use explorer_gpui::ui::workspace::{NavigateTo, WorkspaceView};
use gpui_kit::test::TestWindowExt;
use gpui_kit::InputEvent as _;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Hsla, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Quad, ScrollDelta,
    ScrollEvent, SharedString, TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

const FOLDERS: [&str; 6] = [
    "Downloads",
    "Documents",
    "Pictures",
    "Documents/project/src",
    "my-project/src",
    "Music",
];

fn wire(p: &std::path::Path) -> String {
    common::wire(p)
}

/// A window `width` wide over root/{Downloads, Documents/project/src,
/// Pictures, my-project/src/index.ts, Music}.
fn fixture(cx: &mut TestAppContext, width: f32) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    for f in FOLDERS {
        fs::create_dir_all(root.join(f)).unwrap();
    }
    fs::write(root.join("my-project/src/index.ts"), "").unwrap();
    let start = wire(&root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(width), px(720.)),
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

/// Opens tabs until there are `count`, cycling through the fixture's
/// folders; the last one stays active.
fn open_tabs(cx: &mut TestAppContext, fx: &Fixture, count: usize) {
    for i in 1..count {
        run(cx, fx, CommandId::NewTab);
        let folder = fx.root.join(FOLDERS[i % FOLDERS.len()]);
        cx.dispatch_action(fx.handle, NavigateTo(wire(&folder)));
    }
    settle(cx, fx);
    assert_eq!(tab_ids(cx, fx).len(), count);
}

fn tab_ids(cx: &mut TestAppContext, fx: &Fixture) -> Vec<u64> {
    fx.ws.read_with(cx, |ws, _| {
        ws.workspace().tabs().iter().map(|t| t.id).collect()
    })
}

fn active_index(cx: &mut TestAppContext, fx: &Fixture) -> usize {
    fx.ws.read_with(cx, |ws, _| ws.workspace().active_index())
}

fn active_path(cx: &mut TestAppContext, fx: &Fixture) -> String {
    fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).state.path().to_string()
    })
}

fn find(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> Option<Bounds<Pixels>> {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

fn tab(cx: &mut TestAppContext, fx: &Fixture, i: usize) -> Bounds<Pixels> {
    find(cx, fx, ("tab", i)).unwrap_or_else(|| panic!("tab {i}"))
}

fn viewport(cx: &mut TestAppContext, fx: &Fixture) -> Bounds<Pixels> {
    find(cx, fx, "tab-viewport").expect("tab viewport")
}

fn window_width(cx: &mut TestAppContext, fx: &Fixture) -> Pixels {
    cx.update_window(fx.handle, |_, w, _| w.viewport_size().width)
        .unwrap()
}

/// Inside the window, horizontally.
fn reachable(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> bool {
    let width = window_width(cx, fx);
    find(cx, fx, SharedString::from(id.to_string()))
        .is_some_and(|b| b.left() >= px(0.) && b.right() <= width && b.size.width > px(0.))
}

/// The active tab lies inside the strip's viewport.
fn active_visible(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    let i = active_index(cx, fx);
    let t = tab(cx, fx, i);
    let v = viewport(cx, fx);
    t.left() >= v.left() - px(1.) && t.right() <= v.right() + px(1.)
}

/// Texts painted inside `bounds`.
fn texts_in(cx: &mut TestAppContext, fx: &Fixture, bounds: Bounds<Pixels>) -> Vec<String> {
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible() && bounds.contains(&t.bounds().center()))
            .map(|t| t.text().to_string())
            .filter(|t| !t.is_empty())
            .collect()
    })
    .unwrap()
}

fn input(cx: &mut TestAppContext, fx: &Fixture, event: gpui_kit::PlatformInput) {
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(event, cx);
    })
    .unwrap();
    settle(cx, fx);
}

fn down(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>) {
    held(cx, fx, at, None);
    input(
        cx,
        fx,
        MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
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

fn drag_to(cx: &mut TestAppContext, fx: &Fixture, from: Point<Pixels>, to: Point<Pixels>) {
    for step in 1..=6 {
        let f = step as f32 / 6.0;
        let p = point(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f);
        held(cx, fx, p, Some(MouseButton::Left));
    }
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

fn drag_tab(cx: &mut TestAppContext, fx: &Fixture, from: usize, to: usize) {
    let a = tab(cx, fx, from).center();
    let b = tab(cx, fx, to).center();
    down(cx, fx, a);
    drag_to(cx, fx, a, b);
    up(cx, fx, b);
}

fn reordered(before: &[u64], order: &[usize]) -> Vec<u64> {
    order.iter().map(|&i| before[i]).collect()
}

// ── Window controls ────────────────────────────────────────────────────────

/// `TitleBar.svelte`: minimise, maximise and close, 34x30 each, flush right
/// at the bar's top edge after the tab room, drawn by the app even under
/// server-side decorations (the test window's default, as on Hyprland),
/// where gpui-component's `TitleBar` drew none.
#[gpui_kit::test]
fn window_controls_draw_under_server_decorations(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1000.);
    let server = cx
        .update_window(fx.handle, |_, w, _| {
            matches!(w.window_decorations(), gpui_kit::Decorations::Server)
        })
        .unwrap();
    assert!(server, "the test window is server-decorated");
    let bar = find(cx, &fx, "title-bar").expect("title bar");
    assert_eq!(bar.size.height, px(38.));
    let ids = ["window-minimize", "window-maximize", "window-close"];
    let buttons: Vec<Bounds<Pixels>> = ids
        .iter()
        .map(|id| find(cx, &fx, *id).unwrap_or_else(|| panic!("{id} drawn")))
        .collect();
    for (id, b) in ids.iter().zip(&buttons) {
        assert_eq!(b.size, size(px(34.), px(30.)), "{id}: {b:?}");
        assert_eq!(b.top(), bar.top(), "{id} sits at the bar's top edge");
    }
    assert_eq!(buttons[0].right(), buttons[1].left(), "contiguous");
    assert_eq!(buttons[1].right(), buttons[2].left(), "contiguous");
    assert_eq!(buttons[2].right(), window_width(cx, &fx), "flush right");
    let new_tab = find(cx, &fx, "new-tab").expect("new tab");
    assert!(
        new_tab.right() + px(4.) <= buttons[0].left(),
        "the tab room ends 4px before the controls: {new_tab:?}"
    );
}

// ── Tab anatomy ────────────────────────────────────────────────────────────

/// `window-tab-bar.css`: a title clipped by a 16px fade at its right edge
/// (no ellipsis), at most 150px; an inactive tab's close button overlays
/// the title's end instead of taking room from it; the active tab keeps
/// its close button in flow and flares into the pane on two 14px concave
/// fillets at its bottom corners.
#[gpui_kit::test]
fn tab_titles_fade_close_buttons_overlay_and_the_active_tab_has_fillets(cx: &mut TestAppContext) {
    // Crowded enough that inactive titles are shorter than their 150px cap.
    let fx = fixture(cx, 1900.);
    open_tabs(cx, &fx, 18);
    cx.update_window(fx.handle, |_, w, cx| w.click(("tab", 5usize), cx))
        .unwrap();
    settle(cx, &fx);
    let active = active_index(cx, &fx);
    assert_eq!(active, 5);
    let inactive = (active + 1) % 18;

    let tab_b = tab(cx, &fx, inactive);
    let title = find(cx, &fx, ("tab-title", inactive)).expect("title");
    let fade = find(cx, &fx, ("tab-fade", inactive)).expect("fade");
    let close = find(cx, &fx, ("tab-close", inactive)).expect("close");
    assert_eq!(fade.size.width, px(16.), "a 16px fade: {fade:?}");
    assert_eq!(fade.right(), title.right(), "at the title's right edge");
    assert!(title.size.width <= px(150.), "at most 150px: {title:?}");
    // The title runs to the 5px end padding: the close button takes none.
    assert!(
        (title.right() - (tab_b.right() - px(5.))).abs() <= px(0.5),
        "the title spans to the end padding: {title:?} in {tab_b:?}"
    );
    assert!(
        title.right() > close.left(),
        "the close button overlays the title's end: {title:?} / {close:?}"
    );
    assert!(
        (close.right() - (tab_b.right() - px(5.))).abs() <= px(0.5),
        "inside the 5px end padding: {close:?} in {tab_b:?}"
    );
    let content_mid = tab_b.top() + px(2.) + (tab_b.size.height - px(2.)) / 2.;
    assert!(
        (close.center().y - content_mid).abs() <= px(1.),
        "vertically centred: {close:?} in {tab_b:?}"
    );

    let tab_a = tab(cx, &fx, active);
    let close_a = find(cx, &fx, ("tab-close", active)).expect("active close");
    let title_a = find(cx, &fx, ("tab-title", active)).expect("active title");
    assert!(
        title_a.right() <= close_a.left(),
        "the active tab keeps its close button in flow: {title_a:?} / {close_a:?}"
    );
    // Default shares the continuous seam raster (`default.css`, `island_seam`):
    // the active tab's hole and 14px concave feet sit at the active tab's
    // border box, not the inactive tab's.
    let seam_box = cx
        .read_entity(&fx.ws, |ws, _| ws.seam_tab_bounds())
        .expect("active tab seam bounds");
    assert_eq!(seam_box, tab_a, "seam matches active tab border box");
    assert_ne!(seam_box, tab_b, "only the active tab cuts a hole");
}

// ── Painted strip chrome ───────────────────────────────────────────────────
//
// These read the quads of the last frame and resolve which one is on top at
// a point, so they test what is painted rather than which elements exist.

/// The strip's colours in the active theme (`window-tab-bar.css`).
#[derive(Debug, Clone, Copy)]
struct StripColours {
    /// `--tab-surface`: the active tab, its feet and the pane.
    pane: Hsla,
    /// The title bar's shade behind the tabs.
    strip: Hsla,
    /// `--control-fill-secondary`: the inactive tab's hover pill.
    pill: Hsla,
    /// `--surface-stroke`: the feet's ring.
    stroke: Hsla,
}

fn strip_colours(cx: &mut TestAppContext) -> StripColours {
    cx.read(|cx| {
        let tk = Tokens::get(cx);
        StripColours {
            pane: tk.c(|t| t.card.over(t.background)),
            strip: tk.c(|t| t.tab_strip_shade()),
            pill: tk.c(|t| t.control_fill_secondary.over(t.tab_strip_shade())),
            stroke: tk.c(|t| t.surface_stroke.over(t.tab_strip_shade())),
        }
    })
}

fn set_theme(cx: &mut TestAppContext, fx: &Fixture, theme: &str) -> StripColours {
    let theme = theme.to_string();
    cx.update(|cx| AppState::update_settings(cx, |s| s.theme = theme));
    settle(cx, fx);
    strip_colours(cx)
}

/// The last frame's quads in paint order, in window pixels.
fn painted_quads(cx: &mut TestAppContext, fx: &Fixture) -> (Vec<Quad>, f32) {
    common::paint::painted_quads(cx, fx.handle)
}

/// The active tab's feet stand whole in the seam raster, opening onto the
/// pane's fill, with the continuous outline ring and the concave cut-out
/// showing the strip: checked at the foot's inner bottom corner (the flare),
/// on the ring and inside the circle.
fn assert_feet(cx: &mut TestAppContext, fx: &Fixture, case: &str) {
    use explorer_gpui::domain::island_seam::{painted_stroke, TAB_FILLET};
    let active = active_index(cx, fx);
    let t = tab(cx, fx, active);
    let row = find(cx, fx, "title-row").expect("title-row");
    let lt = cx
        .update_window(fx.handle, |_, w, cx| ui::layout::tokens(w, cx))
        .unwrap();
    let zoom = cx.read(|cx| AppState::get(cx).settings.zoom_level as f32 / 100.);
    let (_, device) = painted_quads(cx, fx);
    let scale = zoom * device;
    let seam = cx.read_entity(&fx.ws, |ws, _| ws.seam(&lt.tab, zoom, device, row));
    let contour = seam
        .tab
        .unwrap_or_else(|| panic!("{case}: active tab {active} has no seam contour"));
    assert_eq!(contour.fillet, TAB_FILLET, "{case}: full 14px concave foot");
    let seam_box = cx
        .read_entity(&fx.ws, |ws, _| ws.seam_tab_bounds())
        .unwrap_or_else(|| panic!("{case}: no seam bounds for active tab {active}"));
    assert_eq!(seam_box, t, "{case}: seam matches active tab border box");
    let stroke = painted_stroke(scale);
    let raster = seam.rasterize(scale, stroke);
    let at = |x_css: f32, y_css: f32| {
        raster.at(
            (x_css * scale)
                .floor()
                .clamp(0.0, (raster.width - 1) as f32) as u32,
            (y_css * scale)
                .floor()
                .clamp(0.0, (raster.height - 1) as f32) as u32,
        )
    };
    for left in [true, false] {
        let side = if left { "left" } else { "right" };
        // The circle is centred on the foot's outer top corner.
        let (cx0, cy0) = if left {
            (contour.left - contour.fillet, contour.base - contour.fillet)
        } else {
            (
                contour.right + contour.fillet,
                contour.base - contour.fillet,
            )
        };
        let toward_tab = if left { 1.0 } else { -1.0 };
        let sample = |dx: f32, dy: f32| at(cx0 + dx * toward_tab, cy0 + dy);
        let flare = sample(13.5, 13.5);
        assert_eq!(
            flare.3, 0,
            "{case}: {side} foot's flare opens onto the pane, got {flare:?}"
        );
        let ring = sample(14.5 / 2f32.sqrt(), 14.5 / 2f32.sqrt());
        assert!(
            ring.3 > 0 && ring != seam.shade,
            "{case}: {side} foot's ring paints the outline over shade {:?}, got {ring:?}",
            seam.shade
        );
        let hole = sample(4.5, 4.5);
        assert_eq!(
            hole, seam.shade,
            "{case}: {side} foot's circle shows the strip {:?}, got {hole:?}",
            seam.shade
        );
    }
}

/// PX-3b: Default and Floating Islands draw the active tab's rounded top
/// corners, vertical sides, concave feet and strip base from one continuous
/// seam path at 100%, 125% and 140% zoom: no vertical hairline protrudes
/// above the rounded top corner, no horizontal step breaks the side->foot
/// join, and no vertical step breaks the foot->base join.
#[gpui_kit::test]
fn the_active_tab_seam_joins_cleanly_at_corners_feet_and_base(cx: &mut TestAppContext) {
    use explorer_gpui::domain::island_seam::painted_stroke;
    use explorer_gpui::domain::layout::{DEFAULT_ID, FLOATING_ISLANDS_ID};
    for layout in [DEFAULT_ID, FLOATING_ISLANDS_ID] {
        for theme in ["light", "dark"] {
            for zoom in [100u32, 125, 140] {
                let fx = fixture(cx, 1200.);
                cx.update(|cx| {
                    AppState::update_settings(cx, |s| {
                        s.layout_theme = layout.into();
                        s.theme = theme.into();
                        s.zoom_level = zoom as f64;
                    });
                });
                settle(cx, &fx);
                open_tabs(cx, &fx, 3);
                cx.update_window(fx.handle, |_, w, cx| w.click(("tab", 1usize), cx))
                    .unwrap();
                settle(cx, &fx);
                let case = format!("{layout} {theme} {zoom}%");
                let tab_b = tab(cx, &fx, 1);
                let seam_box = cx
                    .read_entity(&fx.ws, |ws, _| ws.seam_tab_bounds())
                    .unwrap_or_else(|| panic!("{case}: missing seam bounds"));
                assert_eq!(
                    seam_box, tab_b,
                    "{case}: seam contour shares the active tab's border box (including accent top)"
                );
                let row = find(cx, &fx, "title-row").expect("title-row");
                let lt = cx
                    .update_window(fx.handle, |_, w, cx| ui::layout::tokens(w, cx))
                    .unwrap();
                let (_, device) = painted_quads(cx, &fx);
                let z = zoom as f32 / 100.;
                let scale = z * device;
                let seam = cx.read_entity(&fx.ws, |ws, _| ws.seam(&lt.tab, z, device, row));
                let c = seam.tab.expect("contour");
                let stroke = painted_stroke(scale);
                let p = seam.rasterize(scale, stroke);
                let px_x = |css: f32| (css * scale).floor() as u32;
                let px_y = |css: f32| (css * scale).floor() as u32;
                // 1. Outside the rounded top corners: never a vertical hairline protrusion.
                if layout == DEFAULT_ID {
                    assert_eq!(
                        p.at(px_x(c.left + 0.5), px_y(c.top + 0.5)),
                        seam.shade,
                        "{case}: no hairline protrudes above the top-left rounded corner"
                    );
                    assert_eq!(
                        p.at(px_x(c.right - 0.5), px_y(c.top + 0.5)),
                        seam.shade,
                        "{case}: no hairline protrudes above the top-right rounded corner"
                    );
                }
                // 2. Vertical side -> concave foot join: continuous outline at
                // the tab's left edge with no horizontal jump across y = base - fillet.
                let join_y = px_y(c.base - c.fillet);
                let left_x = px_x(c.left);
                for dy in [-1i32, 0, 1] {
                    let y = (join_y as i32 + dy) as u32;
                    let on_edge = (left_x.saturating_sub(1)..=left_x + 1)
                        .any(|x| p.at(x, y) != seam.shade && p.at(x, y).3 > 0);
                    assert!(
                        on_edge,
                        "{case}: continuous outline across left side->foot join at y={y}"
                    );
                }
                // 3. Concave foot -> strip base join: base outline stays on
                // seam.base right up to the foot tangent with zero 1px step.
                let base_y = px_y(seam.base);
                let foot_x = px_x(c.left - c.fillet);
                assert_eq!(
                    p.at(foot_x.saturating_sub(2), base_y),
                    seam.edge,
                    "{case}: strip base outline immediately outside left foot"
                );
                assert!(
                    p.at(foot_x, base_y).3 > 0 && p.at(foot_x, base_y) != seam.shade,
                    "{case}: foot tangent meets strip base on row {base_y}"
                );
                // 4. Open onto the pane under the active tab and its feet.
                for x_css in [
                    c.left - c.fillet + 6.0,
                    (c.left + c.right) / 2.0,
                    c.right + c.fillet - 6.0,
                ] {
                    assert_eq!(
                        p.at(px_x(x_css), base_y).3,
                        0,
                        "{case}: open onto pane at x={x_css}"
                    );
                }
            }
        }
    }
}

/// Every active tab stands on both feet whatever its place: alone, last,
/// first, between two tabs, and at either end of an overflowing strip, in
/// light and dark themes. The last tab's right foot used to be clipped by
/// the scroller, which ended at the tab's own edge while the strip fit.
#[gpui_kit::test]
fn every_active_tab_stands_on_both_feet(cx: &mut TestAppContext) {
    for theme in ["dark", "light"] {
        let fx = fixture(cx, 1000.);
        set_theme(cx, &fx, theme);
        assert_feet(cx, &fx, &format!("{theme}: the only tab"));
        open_tabs(cx, &fx, 2);
        assert_feet(cx, &fx, &format!("{theme}: the last of two"));
        cx.update_window(fx.handle, |_, w, cx| w.click(("tab", 0usize), cx))
            .unwrap();
        settle(cx, &fx);
        assert_eq!(active_index(cx, &fx), 0);
        assert_feet(cx, &fx, &format!("{theme}: the first of two"));
        run(cx, &fx, CommandId::NewTab);
        assert_eq!(tab_ids(cx, &fx).len(), 3);
        cx.update_window(fx.handle, |_, w, cx| w.click(("tab", 1usize), cx))
            .unwrap();
        settle(cx, &fx);
        assert_eq!(active_index(cx, &fx), 1);
        assert_feet(cx, &fx, &format!("{theme}: between two"));

        let fx = fixture(cx, 680.);
        set_theme(cx, &fx, theme);
        open_tabs(cx, &fx, 30);
        assert_eq!(active_index(cx, &fx), 29);
        assert_feet(
            cx,
            &fx,
            &format!("{theme}: the end of an overflowing strip"),
        );
        keys(cx, &fx, "ctrl-tab");
        assert_eq!(active_index(cx, &fx), 0);
        assert_feet(
            cx,
            &fx,
            &format!("{theme}: the start of an overflowing strip"),
        );
    }
}

/// `.tab:hover:not(.active)::before`: hovering an inactive tab shows only
/// its inset pill, kept 10px clear of the active tab's foot beside it;
/// nothing else paints over the pill, and nothing dark lands in the tab's
/// bottom corners. The active tab's feet used to paint their cut-out in
/// the strip's shade, a dark square over the neighbour's pill.
#[gpui_kit::test]
fn hovering_an_inactive_tab_shows_only_its_pill(cx: &mut TestAppContext) {
    for theme in ["dark", "light"] {
        let fx = fixture(cx, 1200.);
        let colours = set_theme(cx, &fx, theme);
        open_tabs(cx, &fx, 4);
        cx.update_window(fx.handle, |_, w, cx| w.click(("tab", 1usize), cx))
            .unwrap();
        settle(cx, &fx);
        assert_eq!(active_index(cx, &fx), 1);
        // Before the active tab, after it, and one apart from it.
        for (hovered, side) in [(0usize, "before"), (2, "after"), (3, "apart")] {
            let case = format!("{theme}: tab {hovered} ({side} the active tab)");
            cx.update_window(fx.handle, |_, w, cx| w.hover(("tab", hovered), cx))
                .unwrap();
            settle(cx, &fx);
            let t = f32_bounds(tab(cx, &fx, hovered));
            let (quads, scale) = painted_quads(cx, &fx);
            let pills: Vec<&Quad> = quads
                .iter()
                .filter(|q| {
                    q.background
                        .as_solid()
                        .is_some_and(|c| same(c, colours.pill))
                })
                .filter(|q| {
                    let b = q.bounds;
                    let mid = point(
                        (b.origin.x.0 + b.size.width.0 / 2.) / scale,
                        (b.origin.y.0 + b.size.height.0 / 2.) / scale,
                    );
                    t.contains(&mid)
                })
                .collect();
            let pill = pills
                .first()
                .unwrap_or_else(|| panic!("{case}: no hover pill painted"));
            let pb = Bounds::new(
                point(
                    pill.bounds.origin.x.0 / scale,
                    pill.bounds.origin.y.0 / scale,
                ),
                size(
                    pill.bounds.size.width.0 / scale,
                    pill.bounds.size.height.0 / scale,
                ),
            );
            // Inset 4/2/3/2px from the tab's outer box; 10px on the side
            // that meets the active tab's foot.
            let (inset_left, inset_right) = match side {
                "before" => (2., 10.),
                "after" => (10., 2.),
                _ => (2., 2.),
            };
            let expected = Bounds::from_corners(
                point(t.left() + inset_left, t.top() + 4.),
                point(t.right() - inset_right, t.bottom() - 3.),
            );
            let near = |a: f32, b: f32| (a - b).abs() <= 1.;
            assert!(
                near(pb.left(), expected.left())
                    && near(pb.right(), expected.right())
                    && near(pb.top(), expected.top())
                    && near(pb.bottom(), expected.bottom()),
                "{case}: pill {pb:?}, expected {expected:?} in tab {t:?}"
            );
            // Inside the pill only the pill paints (the title's fade is a
            // gradient into it; the icon and text are sprites).
            // GPUI paints a rounded quad as an interior and edge strips,
            // each masked to its part.
            for p in pixels(pb) {
                if pills.iter().all(|q| paint_at(q, scale, p).is_none()) {
                    continue; // outside its rounded corners
                }
                match top_paint(&quads, scale, p) {
                    Some(Paint::Solid(c)) if same(c, colours.pill) => {}
                    Some(Paint::Gradient) => {}
                    other => panic!(
                        "{case}: {other:?} paints over the pill {:?} at {p:?}",
                        colours.pill
                    ),
                }
            }
            // The tab's bottom corners show the strip (raster or middle-piece
            // shade quad), the pill, or the active tab's surface: never
            // another colour.
            let lt = cx
                .update_window(fx.handle, |_, w, cx| ui::layout::tokens(w, cx))
                .unwrap();
            let shade = ui::theme::hsla(lt.tab.shade);
            let allowed = [
                colours.strip,
                shade,
                colours.pill,
                colours.pane,
                colours.stroke,
            ];
            for corner in [
                Bounds::new(point(t.left(), t.bottom() - 14.), size(14., 14.)),
                Bounds::new(point(t.right() - 14., t.bottom() - 14.), size(14., 14.)),
            ] {
                for p in pixels(corner) {
                    match top_paint(&quads, scale, p) {
                        Some(Paint::Solid(c)) if allowed.iter().any(|a| same(c, *a)) => {}
                        other => panic!("{case}: {other:?} in a bottom corner at {p:?}"),
                    }
                }
            }
        }
    }
}

/// `tauri-tabs-overflow.png`: eighteen tabs in a 1900px window, with the
/// window controls drawn, sit at the WebView's ~93px pitch.
#[gpui_kit::test]
fn a_crowded_strip_matches_the_webview_tab_pitch(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1900.);
    open_tabs(cx, &fx, 18);
    let lefts: Vec<Pixels> = (0..17).map(|i| tab(cx, &fx, i).left()).collect();
    let pitches: Vec<f32> = lefts.windows(2).map(|w| f32::from(w[1] - w[0])).collect();
    for p in &pitches {
        assert!((92.5..=94.5).contains(p), "pitch {p} in {pitches:?}");
    }
}

// ── Sizing and overflow ────────────────────────────────────────────────────

/// `tab-overflow.spec.ts` "crowded tabs compress to icons with readable
/// active tab and reachable controls".
#[gpui_kit::test]
fn crowded_tabs_shrink_to_icons_and_keep_the_controls_reachable(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1000.);
    open_tabs(cx, &fx, 18);
    for id in ["new-tab", "tab-search-button"] {
        assert!(reachable(cx, &fx, id), "{id} inside the window");
    }
    assert!(active_visible(cx, &fx));
    let active = tab(cx, &fx, 17);
    assert!(
        active.size.width >= px(120.),
        "readable active tab: {active:?}"
    );
    let inactive = tab(cx, &fx, 0);
    assert!(inactive.size.width < px(64.), "icon target: {inactive:?}");
    assert!(
        inactive.size.width >= px(32.),
        "never below 32px: {inactive:?}"
    );
    assert!(
        texts_in(cx, &fx, inactive).is_empty(),
        "an icon-only tab hides its title"
    );
    assert!(
        !texts_in(cx, &fx, active).is_empty(),
        "the active tab keeps its title"
    );
    // Tabs line up on the strip's floor without overlapping.
    let lefts: Vec<Pixels> = (0..18).map(|i| tab(cx, &fx, i).left()).collect();
    assert!(lefts.windows(2).all(|w| w[0] < w[1]), "{lefts:?}");
}

/// `tab-overflow.spec.ts` "tab search appears only once tabs crowd (#1881)".
#[gpui_kit::test]
fn tab_search_appears_only_once_tabs_crowd(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1000.);
    open_tabs(cx, &fx, 3);
    assert!(
        find(cx, &fx, "tab-search-button").is_none(),
        "three tabs fit"
    );
    let first = tab(cx, &fx, 0);
    let title = texts_in(cx, &fx, first);
    assert!(!title.is_empty(), "inactive tabs show titles: {title:?}");
    // Narrowing the window squeezes the same tabs to icons.
    let vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    // (No window controls in a headless window: narrower than the spec's
    // 360px to leave the tabs the same room.)
    vcx.simulate_resize(size(px(300.), px(720.)));
    settle(cx, &fx);
    assert!(reachable(cx, &fx, "tab-search-button"));
    assert!(reachable(cx, &fx, "new-tab"));
    let vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_resize(size(px(1000.), px(720.)));
    settle(cx, &fx);
    assert!(find(cx, &fx, "tab-search-button").is_none());
    for _ in 0..15 {
        cx.update_window(fx.handle, |_, w, cx| w.click("new-tab", cx))
            .unwrap();
        settle(cx, &fx);
    }
    assert_eq!(tab_ids(cx, &fx).len(), 18);
    assert!(reachable(cx, &fx, "tab-search-button"));
    cx.update_window(fx.handle, |_, w, cx| w.click("tab-search-button", cx))
        .unwrap();
    settle(cx, &fx);
    let list = find(cx, &fx, "tab-search").expect("the search opens");
    assert!(texts_in(cx, &fx, list).contains(&"18 tabs".to_string()));
    keys(cx, &fx, "escape");
    assert!(find(cx, &fx, "tab-search").is_none(), "Escape closes it");
    for _ in 0..15 {
        keys(cx, &fx, "ctrl-w");
    }
    assert_eq!(tab_ids(cx, &fx).len(), 3);
    assert!(find(cx, &fx, "tab-search-button").is_none());
}

/// `tab-overflow.spec.ts` "extreme overflow reveals shortcut, new and
/// surviving tabs after resize and zoom".
#[gpui_kit::test]
fn an_overflowing_strip_reveals_the_active_tab_through_every_change(cx: &mut TestAppContext) {
    let fx = fixture(cx, 680.);
    open_tabs(cx, &fx, 60);
    assert!(active_visible(cx, &fx), "the newest tab, at the end");
    keys(cx, &fx, "ctrl-tab");
    assert_eq!(active_index(cx, &fx), 0);
    assert!(active_visible(cx, &fx), "wrapped to the first tab");
    keys(cx, &fx, "ctrl-shift-tab");
    assert_eq!(active_index(cx, &fx), 59);
    assert!(active_visible(cx, &fx), "back to the last");
    cx.update_window(fx.handle, |_, w, cx| w.click("new-tab", cx))
        .unwrap();
    settle(cx, &fx);
    assert_eq!(tab_ids(cx, &fx).len(), 61);
    assert!(active_visible(cx, &fx), "a new tab");
    keys(cx, &fx, "ctrl-w");
    assert_eq!(tab_ids(cx, &fx).len(), 60);
    assert!(active_visible(cx, &fx), "after a close");
    let vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_resize(size(px(320.), px(720.)));
    settle(cx, &fx);
    assert!(active_visible(cx, &fx), "after a resize");
    assert!(reachable(cx, &fx, "new-tab"));
    assert!(reachable(cx, &fx, "tab-search-button"));
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 125.));
    settle(cx, &fx);
    assert!(active_visible(cx, &fx), "after zooming");
    assert!(reachable(cx, &fx, "new-tab"));
}

/// One frame on the fake clock: advance it, run what woke, and draw.
fn frame(cx: &mut TestAppContext, fx: &Fixture, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
}

/// `tab-overflow.spec.ts` "a new tab opens from a small seed to its full
/// width with no jump" and "the new-tab button rides behind a tab sliding
/// in": the new active tab draws from its 34px seed on the first frame,
/// grows every frame without a jump, and New tab keeps its gap to it.
#[gpui_kit::test]
fn a_new_tab_grows_from_its_seed_with_the_new_tab_button_behind_it(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    open_tabs(cx, &fx, 2);
    let gap = |cx: &mut TestAppContext, last: usize| {
        f32::from(find(cx, &fx, "new-tab").expect("new tab").left() - tab(cx, &fx, last).right())
    };
    let settled = gap(cx, 1);
    cx.update(|cx| cx.set_reduce_motion(false));
    run(cx, &fx, CommandId::NewTab);
    assert_eq!(active_index(cx, &fx), 2);
    let mut widths = vec![f32::from(tab(cx, &fx, 2).size.width)];
    assert!(
        (widths[0] - 34.).abs() < 0.5,
        "the first frame shows the seed: {widths:?}"
    );
    for _ in 0..14 {
        let g = gap(cx, 2);
        assert!(
            (g - settled).abs() < 0.5,
            "New tab rides behind: {g} vs {settled}"
        );
        frame(cx, &fx, 16);
        widths.push(f32::from(tab(cx, &fx, 2).size.width));
    }
    frame(cx, &fx, 200);
    let full = f32::from(tab(cx, &fx, 2).size.width);
    widths.push(full);
    assert!(full > 100., "grown to a full tab: {widths:?}");
    assert!(
        widths.windows(2).all(|w| w[1] >= w[0] - 0.01),
        "never shrinks: {widths:?}"
    );
    let biggest = widths.windows(2).map(|w| w[1] - w[0]).fold(0., f32::max);
    assert!(biggest < (full - 34.) * 0.5, "no jump: {widths:?}");
    assert!(
        widths
            .iter()
            .filter(|w| **w > 34.5 && **w < full - 0.5)
            .count()
            >= 3
    );
    assert!((gap(cx, 2) - settled).abs() < 0.5);
    // Reduced motion opens the next tab at its full width.
    cx.update(|cx| cx.set_reduce_motion(true));
    run(cx, &fx, CommandId::NewTab);
    assert!(f32::from(tab(cx, &fx, 3).size.width) > 100.);
}

/// AUD-7b (`WindowTabBar.svelte:660`, `tabSlide` out, `b8157490a`): a
/// closed tab shrinks out over 120ms, drawn unselected where it stood, its
/// content fading first, with New tab riding in behind it; it then leaves
/// the strip. Under reduced motion it goes at once.
#[gpui_kit::test]
fn a_closed_tab_shrinks_out_with_the_new_tab_button_behind_it(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    open_tabs(cx, &fx, 3);
    let gap = |cx: &mut TestAppContext, last: Bounds<Pixels>| {
        f32::from(find(cx, &fx, "new-tab").expect("new tab").left() - last.right())
    };
    let last = tab(cx, &fx, 2);
    let settled = gap(cx, last);
    let full = f32::from(tab(cx, &fx, 2).size.width);
    let closed = *tab_ids(cx, &fx).last().unwrap();
    let ghost = ("tab-closing", closed as usize);
    cx.update(|cx| cx.set_reduce_motion(false));
    run(cx, &fx, CommandId::CloseTab);
    assert_eq!(tab_ids(cx, &fx).len(), 2);
    let first = find(cx, &fx, ghost).expect("the closed tab, shrinking out");
    assert!(
        (f32::from(first.size.width) - full).abs() < 0.5,
        "{first:?}"
    );
    assert!(first.left() >= tab(cx, &fx, 1).right(), "where it stood");
    let mut widths = vec![f32::from(first.size.width)];
    for _ in 0..6 {
        frame(cx, &fx, 16);
        let Some(b) = find(cx, &fx, ghost) else { break };
        strip_holds_its_invariants(cx, &fx, &format!("closing at {b:?}"));
        let g = gap(cx, b);
        assert!(
            (g - settled).abs() < 0.5,
            "New tab rides behind: {g} vs {settled} at {b:?}"
        );
        widths.push(f32::from(b.size.width));
    }
    assert!(
        widths.windows(2).all(|w| w[1] < w[0]),
        "shrinking: {widths:?}"
    );
    assert!(
        widths.iter().any(|w| *w > 5. && *w < full - 5.),
        "{widths:?}"
    );
    frame(cx, &fx, 200);
    assert!(find(cx, &fx, ghost).is_none(), "gone once it has shrunk");
    let last = tab(cx, &fx, 1);
    assert!((gap(cx, last) - settled).abs() < 0.5);
    cx.update(|cx| cx.set_reduce_motion(true));
    run(cx, &fx, CommandId::NewTab);
    let closed = *tab_ids(cx, &fx).last().unwrap();
    run(cx, &fx, CommandId::CloseTab);
    assert!(find(cx, &fx, ("tab-closing", closed as usize)).is_none());
}

/// AUD-7c (#1734 `--tab-width-ease`, `window-tab-bar.css`): while the tabs
/// fit but are compressed, closing one eases the others' widths to their
/// new share over the 120ms close instead of snapping; reduced motion
/// snaps.
#[gpui_kit::test]
fn a_compressed_strips_other_tabs_ease_their_widths_when_one_closes(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1000.);
    open_tabs(cx, &fx, 8);
    cx.update(|cx| cx.set_reduce_motion(false));
    frame(cx, &fx, 400);
    let before = f32::from(tab(cx, &fx, 0).size.width);
    run(cx, &fx, CommandId::CloseTab);
    let first = f32::from(tab(cx, &fx, 0).size.width);
    frame(cx, &fx, 40);
    let mid = f32::from(tab(cx, &fx, 0).size.width);
    frame(cx, &fx, 400);
    let after = f32::from(tab(cx, &fx, 0).size.width);
    assert!(
        after > before + 2.,
        "fewer tabs, wider ones: {before} -> {after}"
    );
    assert!((first - before).abs() < 0.5, "starts where it was: {first}");
    assert!(
        mid > first + 0.5 && mid < after - 0.5,
        "{first} < {mid} < {after}"
    );
    cx.update(|cx| cx.set_reduce_motion(true));
    run(cx, &fx, CommandId::CloseTab);
    let snapped = f32::from(tab(cx, &fx, 0).size.width);
    frame(cx, &fx, 400);
    assert_eq!(snapped, f32::from(tab(cx, &fx, 0).size.width));
}

/// The strip mid-animation: its tabs and a shrinking ghost lie in the
/// viewport, side by side, never overlapping.
fn strip_holds_its_invariants(cx: &mut TestAppContext, fx: &Fixture, context: &str) {
    let surface = cx
        .update_window(fx.handle, |_, w, _| {
            let view = w.find("tab-viewport").bounds();
            common::layout::collect(
                w,
                "tab strip",
                &["tab-viewport"],
                common::layout::Rect::of(view),
                common::layout::Axis::X,
                |id| {
                    let n = id
                        .strip_prefix("tab-closing-")
                        .or_else(|| id.strip_prefix("tab-"))?;
                    n.parse::<u64>()
                        .is_ok()
                        .then_some(common::layout::Role::Item)
                },
            )
        })
        .unwrap();
    assert!(
        surface.nodes.len() >= 3,
        "{context}: two tabs and the ghost"
    );
    common::layout::assert_clean(&surface, context);
}

/// `window-tab-bar.css` `.fade-start`/`.fade-end`: an overflowing strip
/// fades its tabs out under each end with more tabs past it, and a strip
/// that fits fades nothing.
#[gpui_kit::test]
fn an_overflowing_strip_fades_only_the_ends_with_more_tabs(cx: &mut TestAppContext) {
    let fx = fixture(cx, 680.);
    open_tabs(cx, &fx, 3);
    let fades = |cx: &mut TestAppContext| {
        (
            find(cx, &fx, "tab-fade-start").is_some(),
            find(cx, &fx, "tab-fade-end").is_some(),
        )
    };
    assert_eq!(fades(cx), (false, false), "a strip that fits");
    for _ in 3..30 {
        run(cx, &fx, CommandId::NewTab);
    }
    assert_eq!(fades(cx), (true, false), "scrolled to the newest tab");
    let fade = find(cx, &fx, "tab-fade-start").unwrap();
    let v = viewport(cx, &fx);
    assert!((fade.left() - v.left()).abs() < px(1.), "{fade:?} {v:?}");
    keys(cx, &fx, "ctrl-tab");
    assert_eq!(active_index(cx, &fx), 0);
    assert_eq!(fades(cx), (false, true), "at the first tab");
    cx.update_window(fx.handle, |_, w, cx| w.click("tab-scroll-right", cx))
        .unwrap();
    settle(cx, &fx);
    assert_eq!(fades(cx), (true, true), "between the ends");
    let end = find(cx, &fx, "tab-fade-end").unwrap();
    assert!((end.right() - viewport(cx, &fx).right()).abs() < px(1.));
}

/// PIX-4(f), `tabs-overflow-fade-start` of parity run 2026-12-14: the
/// WebView's `.tab-scroll-btn`s sit at the scroll group's ends
/// (`window-tab-bar.css`: `left: 0`/`right: 0` of `.tab-scroll-group`),
/// where the first tab starts unscrolled and 5px before New tab (the
/// area's 1px gap and its 4px margin); GPUI drew
/// them at the viewport's ends, 12px and 15px further out. The fade mask
/// is the viewport's (`--tab-fade-in: bleed + scroll-btn-w`), so its solid
/// part runs to the arrow's inner edge and ramps 24px on. The picker's
/// chevron is its own 12px glyph in `--text-secondary`, not the kit's
/// 14px one in the tertiary.
#[gpui_kit::test]
fn the_scroll_arrows_and_picker_sit_where_the_webviews_do(cx: &mut TestAppContext) {
    let fx = fixture(cx, 680.);
    for _ in 1..30 {
        run(cx, &fx, CommandId::NewTab);
    }
    keys(cx, &fx, "ctrl-tab");
    assert_eq!(active_index(cx, &fx), 0, "scrolled to the first tab");
    let v = viewport(cx, &fx);
    let lead = tab(cx, &fx, 0).left() - v.left();
    let end = find(cx, &fx, "tab-scroll-right").expect("an end arrow");
    let new_tab = find(cx, &fx, "new-tab").unwrap();
    assert!(
        (end.right() - (new_tab.left() - px(5.))).abs() < px(0.5),
        "the end arrow ends 5px before New tab: {end:?} {new_tab:?}"
    );
    let fade = find(cx, &fx, "tab-fade-end").unwrap();
    assert!((fade.right() - v.right()).abs() < px(0.5), "{fade:?} {v:?}");
    assert!(
        (fade.left() - (end.left() - px(24.))).abs() < px(0.5),
        "solid under the end arrow, ramping 24px before it: {fade:?} {end:?}"
    );
    cx.update_window(fx.handle, |_, w, cx| w.click("tab-scroll-right", cx))
        .unwrap();
    settle(cx, &fx);
    let start = find(cx, &fx, "tab-scroll-left").expect("a start arrow");
    assert!(
        (start.left() - (v.left() + lead)).abs() < px(0.5),
        "the start arrow sits where the first tab starts: {start:?} lead {lead:?}"
    );
    let fade = find(cx, &fx, "tab-fade-start").unwrap();
    assert!(
        (fade.right() - (start.right() + px(24.))).abs() < px(0.5),
        "solid under the start arrow, ramping 24px past it: {fade:?} {start:?}"
    );

    let secondary = cx.read(|cx| explorer_gpui::ui::theme::Tokens::get(cx).c(|t| t.text_secondary));
    let glyphs: Vec<(gpui_kit::Hsla, f32)> = cx
        .update_window(fx.handle, |_, w, _| {
            let button = w.find("tab-search-button").bounds();
            let scale = w.scale_factor();
            w.painted_monochrome_sprites()
                .into_iter()
                .filter(|s| {
                    let c = s.bounds.center();
                    button.contains(&point(px(c.x.0 / scale), px(c.y.0 / scale)))
                })
                .map(|s| (s.color, s.bounds.size.width.0 / scale))
                .collect()
        })
        .unwrap();
    assert_eq!(glyphs.len(), 1, "one chevron: {glyphs:?}");
    assert_eq!(glyphs[0].0, secondary, "in --text-secondary");
    assert!((glyphs[0].1 - 12.).abs() < 0.5, "a 12px glyph: {glyphs:?}");
}

/// PIX-1213 (f), `tabs-overflow-fade-start` of parity run 2026-12-13: with
/// motion on, each new tab slides in from its 34px seed, so a reveal made
/// at the first frame scrolled only to the strip's painted end and left the
/// grown newest tab clipped under the right arrow. `WindowTabBar.svelte`'s
/// `onintroend` reveals the active tab again once its slide ends
/// (`revealActiveTab`): the newest tab sits fully in view at the end, with
/// no right arrow.
#[gpui_kit::test]
fn the_newest_tab_is_revealed_again_once_its_slide_in_ends(cx: &mut TestAppContext) {
    let fx = fixture(cx, 680.);
    cx.update(|cx| cx.set_reduce_motion(false));
    for _ in 0..30 {
        run(cx, &fx, CommandId::NewTab);
        // Real-time pacing: past the slide, as the harness's 0.4s waits are.
        frame(cx, &fx, 400);
    }
    assert!(active_visible(cx, &fx), "the newest tab, grown, in view");
    assert!(
        find(cx, &fx, "tab-scroll-right").is_none(),
        "at the end of the strip: no right arrow"
    );
    assert!(find(cx, &fx, "tab-fade-end").is_none(), "and no end fade");
}

/// `tab-overflow.spec.ts` "scroll arrows and wheel browse tabs without
/// changing selection".
#[gpui_kit::test]
fn arrows_and_the_wheel_browse_tabs_without_activating_them(cx: &mut TestAppContext) {
    let fx = fixture(cx, 680.);
    open_tabs(cx, &fx, 30);
    let last = tab(cx, &fx, 29).left();
    assert!(
        find(cx, &fx, "tab-scroll-right").is_none(),
        "at the end already"
    );
    cx.update_window(fx.handle, |_, w, cx| w.click("tab-scroll-left", cx))
        .unwrap();
    settle(cx, &fx);
    let browsed = tab(cx, &fx, 29).left();
    assert!(
        browsed > last,
        "the strip scrolled left: {last:?} -> {browsed:?}"
    );
    assert_eq!(active_index(cx, &fx), 29, "selection unchanged");
    assert!(find(cx, &fx, "tab-scroll-right").is_some());
    // A vertical wheel over the strip scrolls it sideways.
    let at = viewport(cx, &fx).center();
    input(
        cx,
        &fx,
        ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(200.))),
            modifiers: Modifiers::default(),
            touch_phase: gpui_kit::TouchPhase::Moved,
            source: Default::default(),
        }
        .to_platform_input(),
    );
    let wheeled = tab(cx, &fx, 29).left();
    assert!(wheeled > browsed, "{browsed:?} -> {wheeled:?}");
    assert_eq!(active_index(cx, &fx), 29);
    // Picking the current tab from search reveals it again.
    cx.update_window(fx.handle, |_, w, cx| w.click("tab-search-button", cx))
        .unwrap();
    settle(cx, &fx);
    keys(cx, &fx, "up enter"); // the highlight wraps to the current, last tab
    assert_eq!(active_index(cx, &fx), 29);
    assert!(active_visible(cx, &fx));
}

// ── Tab search ─────────────────────────────────────────────────────────────

/// `tab-overflow.spec.ts` "tab search distinguishes duplicate names by path
/// and activates an offscreen folder".
#[gpui_kit::test]
fn tab_search_filters_by_path_and_activates_an_offscreen_tab(cx: &mut TestAppContext) {
    let fx = fixture(cx, 680.);
    open_tabs(cx, &fx, 30);
    cx.update_window(fx.handle, |_, w, cx| w.click("tab-search-button", cx))
        .unwrap();
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| w.input("my-project src", cx))
        .unwrap();
    settle(cx, &fx);
    let list = find(cx, &fx, "tab-search").unwrap();
    let shown = texts_in(cx, &fx, list);
    assert!(shown.contains(&"5 tabs".to_string()), "{shown:?}");
    let project = wire(&fx.root.join("my-project/src"));
    assert!(
        shown.iter().any(|t| t == &project),
        "paths tell the srcs apart: {shown:?}"
    );
    assert!(
        !shown
            .iter()
            .any(|t| t == &wire(&fx.root.join("Documents/project/src"))),
        "the other src is filtered out"
    );
    keys(cx, &fx, "enter");
    assert!(
        find(cx, &fx, "tab-search").is_none(),
        "Enter closes the search"
    );
    assert_eq!(active_index(cx, &fx), 4, "the first match");
    assert_eq!(active_path(cx, &fx), project);
    assert!(active_visible(cx, &fx), "scrolled into view");

    cx.update_window(fx.handle, |_, w, cx| w.click("tab-search-button", cx))
        .unwrap();
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| w.input("no-such-open-folder", cx))
        .unwrap();
    settle(cx, &fx);
    let list = find(cx, &fx, "tab-search").unwrap();
    assert!(texts_in(cx, &fx, list).contains(&"No matching tabs".to_string()));
    keys(cx, &fx, "escape");
    assert!(find(cx, &fx, "tab-search").is_none());
    assert_eq!(active_index(cx, &fx), 4, "Escape changes nothing");
}

/// The search lists the tabs as they were when it opened; a tab opened
/// meanwhile (Ctrl+T works in its field) does not make a pick activate the
/// wrong one.
#[gpui_kit::test]
fn tab_search_activates_the_tab_it_listed_after_the_strip_changes(cx: &mut TestAppContext) {
    let fx = fixture(cx, 680.);
    open_tabs(cx, &fx, 30);
    run(cx, &fx, CommandId::NextTab);
    assert_eq!(active_index(cx, &fx), 0, "wrapped to the first tab");
    cx.update_window(fx.handle, |_, w, cx| w.click("tab-search-button", cx))
        .unwrap();
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| w.input("my-project src", cx))
        .unwrap();
    settle(cx, &fx);
    let count = tab_ids(cx, &fx).len();
    keys(cx, &fx, "ctrl-t");
    assert_eq!(
        tab_ids(cx, &fx).len(),
        count + 1,
        "a tab opened under the search"
    );
    // The first match was tab 4 when the list was made; it is tab 5 now.
    cx.update_window(fx.handle, |_, w, cx| {
        w.click(("tab-search-result", 4usize), cx)
    })
    .unwrap();
    settle(cx, &fx);
    assert!(find(cx, &fx, "tab-search").is_none());
    assert_eq!(active_path(cx, &fx), wire(&fx.root.join("my-project/src")));
}

/// The picker's arrows move the highlight; a press outside closes it and the
/// button toggles it (`tab-overflow.spec.ts` "picker supports arrow
/// selection, pointer dismissal and zoomed narrow placement").
#[gpui_kit::test]
fn tab_search_keys_pointer_dismissal_and_placement(cx: &mut TestAppContext) {
    let fx = fixture(cx, 680.);
    open_tabs(cx, &fx, 20);
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 130.));
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| w.click("tab-search-button", cx))
        .unwrap();
    settle(cx, &fx);
    let list = find(cx, &fx, "tab-search").expect("open");
    let width = window_width(cx, &fx);
    assert!(
        list.left() >= px(0.) && list.right() <= width,
        "onscreen: {list:?}"
    );
    let button = find(cx, &fx, "tab-search-button").unwrap();
    assert!(list.top() >= button.bottom(), "under its button");
    keys(cx, &fx, "down down enter");
    assert_eq!(active_index(cx, &fx), 2, "two steps down from the first");
    // The button toggles; a press elsewhere dismisses.
    cx.update_window(fx.handle, |_, w, cx| w.click("tab-search-button", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(find(cx, &fx, "tab-search").is_some());
    cx.update_window(fx.handle, |_, w, cx| w.click("tab-search-button", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(
        find(cx, &fx, "tab-search").is_none(),
        "the button closes it"
    );
    cx.update_window(fx.handle, |_, w, cx| w.click("tab-search-button", cx))
        .unwrap();
    settle(cx, &fx);
    let list = find(cx, &fx, "tab-search").unwrap();
    let elsewhere = point(list.left() - px(40.), list.bottom() + px(40.));
    down(cx, &fx, elsewhere);
    up(cx, &fx, elsewhere);
    assert!(
        find(cx, &fx, "tab-search").is_none(),
        "a press outside closes it"
    );
    assert_eq!(active_index(cx, &fx), 2);
}

// ── Drag-reorder ───────────────────────────────────────────────────────────

/// AUD-3, `WindowTabBar.svelte`'s file drops: an entry dragged onto
/// another window tab lights it (`.tab.file-drop-target`: an accent ring
/// with a glow over a 15% accent fill, lifted 1px) and dropped there moves
/// into that tab's folder; with the copy modifier it copies, and dropped on
/// its own folder's tab it stays put, never duplicated (`dropIntoDirectory`
/// skips entries already in the folder).
#[gpui_kit::test]
fn files_dropped_on_a_tab_go_into_its_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1000.);
    fs::write(fx.root.join("memo.txt"), "memo").unwrap();
    fs::write(fx.root.join("plan.txt"), "plan").unwrap();
    open_tabs(cx, &fx, 2);
    // Tab 1 lists Documents; tab 0, the root, is the one shown.
    cx.update_window(fx.handle, |_, w, cx| w.click(("tab", 0usize), cx))
        .unwrap();
    settle(cx, &fx);
    assert_eq!(active_path(cx, &fx), wire(&fx.root));
    run(cx, &fx, CommandId::Refresh);
    let row = |cx: &mut TestAppContext, name: &str| {
        let id = SharedString::from(format!("entry-{}", wire(&fx.root.join(name))));
        let b = find(cx, &fx, id).unwrap_or_else(|| panic!("{name} listed"));
        point(b.left() + px(120.), b.center().y)
    };
    let rest = tab(cx, &fx, 1);
    let from = row(cx, "memo.txt");
    down(cx, &fx, from);
    drag_to(cx, &fx, from, rest.center());
    let lit = tab(cx, &fx, 1);
    assert!(
        (f32::from(rest.top()) - f32::from(lit.top()) - 1.).abs() < 0.01,
        "lifted 1px: {rest:?} -> {lit:?}"
    );
    let (accent, fill) = cx.update(|cx| {
        let tk = Tokens::get(cx);
        (
            tk.c(|t| t.accent),
            tk.c(|t| t.accent.mix(t.card.over(t.background), 15.0)),
        )
    });
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    let inside = point(f32::from(lit.left()) + 3., f32::from(lit.center().y));
    assert!(
        matches!(top_paint(&quads, scale, inside), Some(Paint::Solid(c)) if same(c, fill)),
        "the 15% accent fill: {:?}",
        top_paint(&quads, scale, inside)
    );
    let shadows = cx
        .update_window(fx.handle, |_, w, _| w.painted_shadows())
        .unwrap();
    let outer: Vec<_> = shadows
        .iter()
        .filter(|sh| {
            !sh.inset.as_bool()
                && (sh.shape_bounds.origin.y.0 / scale - f32::from(lit.top())).abs() < 1.5
                && (sh.shape_bounds.size.width.0 / scale - f32::from(lit.size.width)).abs() < 2.5
        })
        .collect();
    assert!(
        outer
            .iter()
            .any(|sh| sh.blur_radius.0 == 0. && same(sh.color, accent)),
        "the 1px accent ring: {outer:?}"
    );
    assert!(
        outer
            .iter()
            .any(|sh| sh.blur_radius.0 > 0. && (sh.color.a - 0.4).abs() < 0.01),
        "the 40% accent glow: {outer:?}"
    );
    up(cx, &fx, lit.center());
    settle(cx, &fx);
    assert!(fx.root.join("Documents/memo.txt").is_file(), "moved in");
    assert!(!fx.root.join("memo.txt").exists(), "a plain drop moves");
    assert_eq!(tab(cx, &fx, 1), rest, "the tab settles when the drag ends");
    // `refreshHover`'s `isNoOpDropPath`: the tab of the folder the file
    // is already in does not light.
    let own = tab(cx, &fx, 0);
    let from = row(cx, "plan.txt");
    down(cx, &fx, from);
    drag_to(cx, &fx, from, own.center());
    drag_to(cx, &fx, own.center(), own.center());
    assert_eq!(tab(cx, &fx, 0), own, "its own folder's tab does not lift");
    up(cx, &fx, own.center());
    settle(cx, &fx);

    let copy = if cfg!(target_os = "macos") {
        Modifiers::alt()
    } else {
        Modifiers::control()
    };
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_modifiers_change(copy);
    // `TestWindowExt::drag` keeps the held modifiers through the release.
    let own = tab(cx, &fx, 0).center();
    let from = row(cx, "plan.txt");
    cx.update_window(fx.handle, |_, w, cx| w.drag(from, own, cx))
        .unwrap();
    settle(cx, &fx);
    let names: Vec<String> = fs::read_dir(&fx.root)
        .unwrap()
        .map(|e| explorer_gpui::domain::wire::name_to_wire(&e.unwrap().file_name()))
        .filter(|n| n.starts_with("plan"))
        .collect();
    assert_eq!(names, ["plan.txt"], "its own folder's tab leaves it be");
    let from = row(cx, "plan.txt");
    let target = tab(cx, &fx, 1).center();
    cx.update_window(fx.handle, |_, w, cx| w.drag(from, target, cx))
        .unwrap();
    settle(cx, &fx);
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_modifiers_change(Modifiers::none());
    assert!(fx.root.join("Documents/plan.txt").is_file(), "copied in");
    assert!(
        fx.root.join("plan.txt").is_file(),
        "the copy modifier keeps it"
    );
}

/// A drag lit over a tab's bottom pixel drops into that tab: the drop is
/// judged from the same unlifted box as the highlight, not from the lifted
/// tab's hitbox, which no longer covers that band.
#[gpui_kit::test]
fn a_lit_tab_takes_the_drop_at_its_bottom_edge(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1000.);
    fs::write(fx.root.join("memo.txt"), "memo").unwrap();
    open_tabs(cx, &fx, 2);
    cx.update_window(fx.handle, |_, w, cx| w.click(("tab", 0usize), cx))
        .unwrap();
    settle(cx, &fx);
    run(cx, &fx, CommandId::Refresh);
    let id = SharedString::from(format!("entry-{}", wire(&fx.root.join("memo.txt"))));
    let b = find(cx, &fx, id).expect("memo listed");
    let from = point(b.left() + px(120.), b.center().y);
    let rest = tab(cx, &fx, 1);
    let edge = point(rest.center().x, rest.bottom() - px(0.5));
    down(cx, &fx, from);
    drag_to(cx, &fx, from, edge);
    drag_to(cx, &fx, edge, edge);
    let lit = tab(cx, &fx, 1);
    assert!(
        lit.top() < rest.top(),
        "lit at its bottom edge: {rest:?} -> {lit:?}"
    );
    up(cx, &fx, edge);
    settle(cx, &fx);
    assert!(
        fx.root.join("Documents/memo.txt").is_file(),
        "the lit tab took the drop"
    );
}

/// `window-tab-drag-polish.spec.ts` "dragging a tab moves the others aside
/// live, then drops it at the shown position".
#[gpui_kit::test]
fn dragging_a_tab_moves_the_others_aside_then_drops_it_there(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    open_tabs(cx, &fx, 4);
    let before = tab_ids(cx, &fx);
    let rest: Vec<Bounds<Pixels>> = (0..4).map(|i| tab(cx, &fx, i)).collect();
    let from = rest[3].center();
    let to = rest[1].center();
    down(cx, &fx, from);
    drag_to(cx, &fx, from, to);
    // Tabs 1 and 2 make room; tab 0 stays; the dragged tab stands in the gap.
    assert!(tab(cx, &fx, 1).left() > rest[1].left() + px(20.));
    assert!(tab(cx, &fx, 2).left() > rest[2].left() + px(20.));
    assert_eq!(tab(cx, &fx, 0).left(), rest[0].left());
    let shown = tab(cx, &fx, 3);
    assert!(shown.left() < rest[3].left() - px(40.));
    assert!(
        (f32::from(shown.left()) - f32::from(rest[1].left())).abs() < 1.,
        "the dragged tab marks its landing slot: {shown:?} vs {:?}",
        rest[1]
    );
    let ghost = find(cx, &fx, "tab-drag-ghost").expect("a ghost follows the pointer");
    assert!(
        find(cx, &fx, "tab-drag-ghost-icon").is_some(),
        "with the tab's icon"
    );
    assert!(
        ghost.left() > to.x && ghost.top() > to.y,
        "beside the pointer"
    );
    assert_eq!(tab_ids(cx, &fx), before, "nothing moves before the drop");
    up(cx, &fx, to);
    assert_eq!(tab_ids(cx, &fx), reordered(&before, &[0, 3, 1, 2]));
    assert!(find(cx, &fx, "tab-drag-ghost").is_none());
    assert_eq!(
        active_index(cx, &fx),
        1,
        "the dragged active tab stays active"
    );
    let settled: Vec<Pixels> = (0..4).map(|i| tab(cx, &fx, i).left()).collect();
    assert!(settled.windows(2).all(|w| w[0] < w[1]), "{settled:?}");
}

/// `window-tab-drag-polish.spec.ts` "moving back to the source slot clears
/// the displacement and Escape restores the order", and the lifetime spec's
/// "Escape cancels an active reorder and later mouseup cannot complete it".
#[gpui_kit::test]
fn escape_cancels_a_drag_and_the_later_release_does_nothing(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    open_tabs(cx, &fx, 4);
    let before = tab_ids(cx, &fx);
    let rest: Vec<Bounds<Pixels>> = (0..4).map(|i| tab(cx, &fx, i)).collect();
    let from = rest[0].center();
    let far = rest[3].center();
    down(cx, &fx, from);
    drag_to(cx, &fx, from, far);
    assert!(tab(cx, &fx, 2).left() < rest[2].left(), "tabs moved aside");
    drag_to(cx, &fx, far, from);
    for (i, r) in rest.iter().enumerate() {
        assert_eq!(tab(cx, &fx, i).left(), r.left(), "tab {i} back at rest");
    }
    drag_to(cx, &fx, from, far);
    keys(cx, &fx, "escape");
    assert!(
        find(cx, &fx, "tab-drag-ghost").is_none(),
        "Escape ends the drag"
    );
    up(cx, &fx, far);
    assert_eq!(
        tab_ids(cx, &fx),
        before,
        "the release after Escape drops nothing"
    );
    assert_eq!(active_index(cx, &fx), 3, "and activates nothing");
    for (i, r) in rest.iter().enumerate() {
        assert_eq!(tab(cx, &fx, i).left(), r.left(), "tab {i} at rest");
    }
    // A later drag of the same tab still works.
    drag_tab(cx, &fx, 0, 2);
    assert_eq!(tab_ids(cx, &fx), reordered(&before, &[1, 2, 0, 3]));
}

/// The lifetime spec: "releasing over another tab reorders the visible
/// tabs" (and back), and a press that never travels stays a click.
#[gpui_kit::test]
fn a_release_reorders_and_a_still_press_is_a_click(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    open_tabs(cx, &fx, 3);
    let before = tab_ids(cx, &fx);
    drag_tab(cx, &fx, 0, 2);
    assert_eq!(tab_ids(cx, &fx), reordered(&before, &[1, 2, 0]));
    drag_tab(cx, &fx, 2, 0);
    assert_eq!(tab_ids(cx, &fx), before);
    assert_eq!(active_index(cx, &fx), 2, "drags do not activate");
    // A short wobble under the threshold is a click.
    let at = tab(cx, &fx, 0).center();
    down(cx, &fx, at);
    held(cx, &fx, at + point(px(2.), px(1.)), Some(MouseButton::Left));
    up(cx, &fx, at + point(px(2.), px(1.)));
    assert_eq!(tab_ids(cx, &fx), before);
    assert_eq!(active_index(cx, &fx), 0, "the click activated the tab");
}

/// Off the strip (below the 36px vertical tear-off threshold) the dragged tab
/// goes home (`tabAreaAtPoint`), so a release there moves nothing.
#[gpui_kit::test]
fn a_tab_dropped_off_the_strip_stays_where_it_was(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    open_tabs(cx, &fx, 3);
    let before = tab_ids(cx, &fx);
    let a = tab(cx, &fx, 0).center();
    let b = tab(cx, &fx, 2).center();
    down(cx, &fx, a);
    drag_to(cx, &fx, a, b);
    let below = b + point(px(0.), px(25.));
    drag_to(cx, &fx, b, below);
    up(cx, &fx, below);
    assert_eq!(tab_ids(cx, &fx), before);
}

/// A press and its release can arrive before the next frame is drawn. The
/// release still ends the press: a later drag elsewhere is not a tab drag.
#[gpui_kit::test]
fn a_click_released_before_the_next_frame_leaves_no_tab_press(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    open_tabs(cx, &fx, 3);
    let before = tab_ids(cx, &fx);
    let at = tab(cx, &fx, 0).center();
    held(cx, &fx, at, None);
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
    assert_eq!(active_index(cx, &fx), 0, "the click activated the tab");
    let far = tab(cx, &fx, 2).center();
    drag_to(cx, &fx, at, far);
    assert!(find(cx, &fx, "tab-drag-ghost").is_none(), "no tab drag");
    up(cx, &fx, far);
    assert_eq!(tab_ids(cx, &fx), before);
}

/// The lifetime spec: "a replacement drag owns the drop after cancelling
/// the previous drag", and a right press cancels.
#[gpui_kit::test]
fn a_new_press_replaces_the_drag_and_another_button_cancels(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    open_tabs(cx, &fx, 3);
    let before = tab_ids(cx, &fx);
    let rest: Vec<Bounds<Pixels>> = (0..3).map(|i| tab(cx, &fx, i)).collect();
    // Drag tab 0 toward the end, then (the release lost) press tab 1.
    down(cx, &fx, rest[0].center());
    drag_to(cx, &fx, rest[0].center(), rest[2].center());
    down(cx, &fx, rest[1].center());
    for (i, r) in rest.iter().enumerate() {
        assert_eq!(tab(cx, &fx, i).left(), r.left(), "tab {i}: old drag gone");
    }
    drag_to(cx, &fx, rest[1].center(), rest[2].center());
    up(cx, &fx, rest[2].center());
    assert_eq!(tab_ids(cx, &fx), reordered(&before, &[0, 2, 1]));
    // A right press mid-drag ends it without a drop.
    let now = tab_ids(cx, &fx);
    down(cx, &fx, rest[0].center());
    drag_to(cx, &fx, rest[0].center(), rest[2].center());
    input(
        cx,
        &fx,
        MouseDownEvent {
            button: MouseButton::Right,
            position: rest[2].center(),
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    up(cx, &fx, rest[2].center());
    assert_eq!(tab_ids(cx, &fx), now);
    keys(cx, &fx, "escape"); // the tab menu the right press opened
}

/// The lifetime spec's unmount case: when the strip goes away (here, tabs
/// close under a drag), the gesture ends with it.
#[gpui_kit::test]
fn closing_tabs_under_a_drag_ends_it(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    open_tabs(cx, &fx, 3);
    let rest: Vec<Bounds<Pixels>> = (0..3).map(|i| tab(cx, &fx, i)).collect();
    down(cx, &fx, rest[0].center());
    drag_to(cx, &fx, rest[0].center(), rest[1].center());
    assert!(find(cx, &fx, "tab-drag-ghost").is_some());
    keys(cx, &fx, "ctrl-w");
    assert!(find(cx, &fx, "tab-drag-ghost").is_none(), "the drag ended");
    let after = tab_ids(cx, &fx);
    up(cx, &fx, rest[1].center());
    assert_eq!(tab_ids(cx, &fx), after, "a stale drop moves nothing");
}

/// `tab-overflow.spec.ts` "edge dragging reaches distant tabs and releases
/// all scrolling on drop or Escape".
#[gpui_kit::test]
fn holding_a_dragged_tab_at_an_edge_scrolls_to_distant_tabs(cx: &mut TestAppContext) {
    let fx = fixture(cx, 680.);
    open_tabs(cx, &fx, 30);
    run(cx, &fx, CommandId::PrevTab); // the strip is scrolled to its end
    let before = tab_ids(cx, &fx);
    let v = viewport(cx, &fx);
    let first_visible = (0..30)
        .find(|&i| tab(cx, &fx, i).left() >= v.left())
        .unwrap();
    assert!(first_visible > 10, "the start is offscreen");
    let from = tab(cx, &fx, 28).center();
    let edge = point(v.left() + px(2.), from.y);
    down(cx, &fx, from);
    drag_to(cx, &fx, from, edge);
    for _ in 0..200 {
        cx.executor().advance_clock(Duration::from_millis(16));
        settle(cx, &fx);
    }
    assert!(
        tab(cx, &fx, 0).left() >= v.left() - px(1.),
        "edge scrolling reached the first tab"
    );
    up(cx, &fx, edge);
    let after = tab_ids(cx, &fx);
    assert_eq!(after[0], before[28], "dropped at the start");
    // Dropping ends the scroll: the strip stays where it is.
    let rest = tab(cx, &fx, 5).left();
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx, &fx);
    assert_eq!(tab(cx, &fx, 5).left(), rest);
}

/// Closing the active middle tab activates its right neighbour (#1749).
#[gpui_kit::test]
fn closing_the_active_middle_tab_activates_its_right_neighbour(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    open_tabs(cx, &fx, 4);
    let before = tab_ids(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| w.click(("tab", 1usize), cx))
        .unwrap();
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| w.click(("tab-close", 1usize), cx))
        .unwrap();
    settle(cx, &fx);
    assert_eq!(tab_ids(cx, &fx), reordered(&before, &[0, 2, 3]));
    assert_eq!(active_index(cx, &fx), 1, "the old right neighbour");
}

/// Right-clicks tab `i` and picks its menu's `item`: Close, Close Others,
/// Close to the Right, Duplicate, (separator), Reopen Closed Tab.
fn tab_menu(cx: &mut TestAppContext, fx: &Fixture, i: usize, item: &str) {
    let index = match item {
        "Close" => 0usize,
        "Close Others" => 1,
        "Close to the Right" => 2,
        "Duplicate" => 3,
        "Reopen Closed Tab" => 4,
        other => panic!("{other}"),
    };
    cx.update_window(fx.handle, |_, w, cx| w.right_click(("tab", i), cx))
        .unwrap();
    settle(cx, fx);
    assert!(find(cx, fx, "tab-menu").is_some(), "the tab menu");
    cx.update_window(fx.handle, |_, w, cx| w.click(("tab-menu-item", index), cx))
        .unwrap();
    settle(cx, fx);
}

/// `window-tab-drag-polish.spec.ts` "tab context menu: Close Others leaves
/// only the clicked tab" and "Close to the Right, Duplicate and Escape".
#[gpui_kit::test]
fn the_tab_menu_closes_others_to_the_right_duplicates_and_reopens(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    open_tabs(cx, &fx, 4);
    let before = tab_ids(cx, &fx);
    tab_menu(cx, &fx, 1, "Close Others");
    assert_eq!(tab_ids(cx, &fx), [before[1]]);
    assert_eq!(active_index(cx, &fx), 0);
    tab_menu(cx, &fx, 0, "Reopen Closed Tab");
    assert_eq!(tab_ids(cx, &fx).len(), 2, "closed tabs are restorable");

    let fx = fixture(cx, 1200.);
    open_tabs(cx, &fx, 4);
    let before = tab_ids(cx, &fx);
    tab_menu(cx, &fx, 1, "Close to the Right");
    assert_eq!(tab_ids(cx, &fx), [before[0], before[1]]);
    assert_eq!(active_index(cx, &fx), 1, "the kept clicked tab");
    tab_menu(cx, &fx, 0, "Duplicate");
    let after = tab_ids(cx, &fx);
    assert_eq!(after.len(), 3);
    assert_eq!(
        (after[0], after[2]),
        (before[0], before[1]),
        "inserted after it"
    );
    assert_eq!(active_index(cx, &fx), 1, "the duplicate is active");
    assert_eq!(
        active_path(cx, &fx),
        wire(&fx.root),
        "of the first tab's folder"
    );
    cx.update_window(fx.handle, |_, w, cx| w.right_click(("tab", 2usize), cx))
        .unwrap();
    settle(cx, &fx);
    keys(cx, &fx, "escape");
    assert_eq!(tab_ids(cx, &fx).len(), 3, "Escape closes the menu only");
}

// ── Split tab titles, rename and workspaces (#1935, #228, #229) ───────────

fn pane_count(cx: &mut TestAppContext, fx: &Fixture) -> usize {
    fx.ws
        .read_with(cx, |ws, _| ws.workspace().active_tab().panes().len())
}

fn tab_texts(cx: &mut TestAppContext, fx: &Fixture, i: usize) -> Vec<String> {
    texts_under(cx, fx, ("tab", i))
}

/// Whether the active tab's pane name `k` is drawn dimmed (`opacity: 0.5`).
fn pane_dimmed(cx: &mut TestAppContext, fx: &Fixture, k: usize) -> bool {
    let tab = active_index(cx, fx);
    cx.update_window(fx.handle, |_, w, _| {
        let within = w.try_find(("tab", tab)).is_some();
        assert!(within);
        let dim = w.try_find(("tab-pane-dim", k)).is_some();
        let plain = w.try_find(("tab-pane", k)).is_some();
        assert!(dim != plain, "pane name {k} drawn exactly once");
        dim
    })
    .unwrap()
}

/// Pictures | Documents: the split opens the parent, focused, which then
/// goes to Documents.
fn split_pictures_documents(cx: &mut TestAppContext, fx: &Fixture) {
    cx.dispatch_action(fx.handle, NavigateTo(wire(&fx.root.join("Pictures"))));
    settle(cx, fx);
    run(cx, fx, CommandId::ToggleDualPane);
    assert_eq!(pane_count(cx, fx), 2);
    cx.dispatch_action(fx.handle, NavigateTo(wire(&fx.root.join("Documents"))));
    settle(cx, fx);
}

/// `split-tab-title.spec.ts`, `pane-tabs.spec.ts` "a multi-pane tab's title
/// names both folders": one name per pane with a rule between them, the
/// active tab dims all but the focused pane's name, and the layout icon
/// fills the focused pane's cell; focus moving between panes moves both.
#[gpui_kit::test]
fn a_split_tab_names_each_pane_and_follows_focus(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    split_pictures_documents(cx, &fx);
    assert_eq!(tab_texts(cx, &fx, 0), ["Pictures", "Documents"]);
    assert!(
        find(cx, &fx, ("tab-pane-sep", 1usize)).is_some(),
        "one rule"
    );
    assert!(find(cx, &fx, ("tab-pane-sep", 2usize)).is_none());
    let icon = find(cx, &fx, "tab-icon-split").expect("the split icon");
    let focus = find(cx, &fx, "split-focus").expect("the focused cell");
    let focus_x = focus.center().x - icon.left();
    assert!(focus_x > icon.size.width / 2., "the right pane is focused");
    assert!(pane_dimmed(cx, &fx, 0), "the other pane's name dims");
    assert!(!pane_dimmed(cx, &fx, 1));

    run(cx, &fx, CommandId::FocusNextPane);
    let icon = find(cx, &fx, "tab-icon-split").unwrap();
    let focus = find(cx, &fx, "split-focus").unwrap();
    assert!(focus.center().x - icon.left() < icon.size.width / 2.);
    assert!(!pane_dimmed(cx, &fx, 0));
    assert!(pane_dimmed(cx, &fx, 1));

    // Another tab active: the split tab dims nothing and fills no cell.
    run(cx, &fx, CommandId::NewTab);
    assert_eq!(tab_texts(cx, &fx, 0), ["Pictures", "Documents"]);
    cx.update_window(fx.handle, |_, w, _| {
        assert!(w.try_find(("tab-pane-dim", 0usize)).is_none());
        assert!(w.try_find(("tab-pane-dim", 1usize)).is_none());
        assert!(w.try_find("split-focus").is_none());
    })
    .unwrap();
}

/// `pane-tabs.spec.ts` "a multi-pane tab can be renamed and reopened from
/// the command palette": a double click turns the title into a field,
/// Enter names the tab and saves the layout as a workspace, and
/// "Workspaces: Open..." brings the two-pane layout back with its name.
#[gpui_kit::test]
fn a_split_tab_renames_and_reopens_as_a_workspace(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    let palette_lists_workspaces = |cx: &mut TestAppContext| {
        run(cx, &fx, CommandId::CommandPalette);
        cx.update_window(fx.handle, |_, w, cx| w.input("Workspaces", cx))
            .unwrap();
        settle(cx, &fx);
        let labels = cx.read_entity(&fx.ws, |ws, cx| {
            ws.picker().expect("the palette").read(cx).item_labels()
        });
        labels.iter().any(|l| l == "Workspaces: Open...")
    };
    assert!(!palette_lists_workspaces(cx), "no workspace saved yet");
    keys(cx, &fx, "escape");

    split_pictures_documents(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| w.double_click(("tab", 0usize), cx))
        .unwrap();
    settle(cx, &fx);
    assert!(
        find(cx, &fx, "tab-rename-input").is_some(),
        "the rename field"
    );
    keys(cx, &fx, "ctrl-a");
    cx.update_window(fx.handle, |_, w, cx| w.input("My Workspace", cx))
        .unwrap();
    keys(cx, &fx, "enter");
    assert!(find(cx, &fx, "tab-rename-input").is_none());
    assert_eq!(tab_texts(cx, &fx, 0), ["My Workspace"]);

    // Collapse to one pane so the restore visibly changes the layout.
    run(cx, &fx, CommandId::ToggleDualPane);
    assert_eq!(pane_count(cx, &fx), 1);

    assert!(palette_lists_workspaces(cx));
    keys(cx, &fx, "enter");
    let picker = fx
        .ws
        .read_with(cx, |ws, _| ws.option_picker())
        .expect("the workspace list");
    assert_eq!(picker.read_with(cx, |p, _| p.labels()), ["My Workspace"]);
    keys(cx, &fx, "enter");
    assert_eq!(pane_count(cx, &fx), 2, "the two-pane layout is back");
    assert_eq!(tab_texts(cx, &fx, 0), ["My Workspace"], "with its name");
    let paths: Vec<String> = fx.ws.read_with(cx, |ws, cx| {
        ws.workspace()
            .active_tab()
            .panes()
            .iter()
            .map(|id| ws.pane(*id).unwrap().read(cx).state.path().to_string())
            .collect()
    });
    assert_eq!(
        paths,
        [
            wire(&fx.root.join("Pictures")),
            wire(&fx.root.join("Documents"))
        ]
    );
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    settle(cx, fx);
}

/// Texts drawn inside the element `id`.
fn texts_under(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> Vec<String> {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible() && t.path().contains(&id))
            .map(|t| t.text().to_string())
            .filter(|t| !t.is_empty())
            .collect()
    })
    .unwrap()
}

/// The dialog as a layout surface: its card in the window, the rows
/// spanning the list, their parts inside them.
fn workspaces_surface(cx: &mut TestAppContext, fx: &Fixture, context: &str) {
    use common::layout::{Axis, Rect, Role};
    cx.update_window(fx.handle, |_, w, _| {
        let vp = w.viewport_size();
        let content = Rect::new(0., 0., f32::from(vp.width), f32::from(vp.height));
        let surface = common::layout::collect(
            w,
            "workspaces",
            &["workspaces-dialog"],
            content,
            Axis::Y,
            |id| {
                if id == "workspaces-dialog" || id == "workspace-list" {
                    Some(Role::Container)
                } else if id.starts_with("workspace-item") || id.starts_with("workspaces-header") {
                    Some(Role::Item)
                } else if id.starts_with("workspace-") {
                    Some(Role::Part)
                } else {
                    None
                }
            },
        );
        common::layout::assert_clean(&surface, context);
        let list = w.try_find("workspace-list").expect("the list").bounds();
        let mut ix = 0usize;
        while let Some(row) = w.try_find(("workspace-item", ix)) {
            let row = row.bounds();
            assert!(
                (row.left() - list.left()).abs() <= px(1.)
                    && (row.right() - list.right()).abs() <= px(1.),
                "{context}: row {ix} {row:?} spans the list {list:?}"
            );
            ix += 1;
        }
    })
    .unwrap();
}

/// PIX-3(n): `.close-btn` is a `<button>`, so its 20px "×" takes the font's
/// `line-height: normal`, not the dialog's 1.5, and the header (and every row
/// under it) is as tall as that button's 4px padding allows.
#[gpui_kit::test]
fn the_workspaces_close_button_takes_a_buttons_normal_line_height(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    run(cx, &fx, CommandId::ManageWorkspaces);
    let close = find(cx, &fx, "workspaces-close").expect("the close button");
    let line = explorer_gpui::domain::dialog::webkit_normal_line(20., 1.0);
    assert!(
        (f32::from(close.size.height) - (line + 8.)).abs() <= 1.0,
        "{close:?}: a {line}px line and 4px padding"
    );
    assert!(
        close.size.height < px(20. * 1.5 + 8.),
        "not the inherited 1.5 line height: {close:?}"
    );
}

/// `WorkspaceDialog.svelte`: "Workspaces: Manage..." lists the saved
/// layouts; "+ Save Current Layout" saves this window's tabs under a typed
/// name (the same name updates it), the pencil renames a row, the cross
/// deletes it, Escape steps back from a rename to the list and then closes,
/// and clicking a row brings its layout back.
#[gpui_kit::test]
fn the_workspaces_dialog_saves_renames_deletes_and_restores(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    let open = |cx: &mut TestAppContext| find(cx, &fx, "workspaces-dialog").is_some();
    split_pictures_documents(cx, &fx);
    run(cx, &fx, CommandId::ManageWorkspaces);
    assert!(open(cx), "Manage... opens the dialog");
    assert!(texts_under(cx, &fx, "workspaces-dialog")
        .iter()
        .any(|t| t == "No saved workspaces yet"));
    keys(cx, &fx, "escape");
    assert!(!open(cx));
    run(cx, &fx, CommandId::SaveWorkspace);
    assert!(open(cx), "Save Current Layout opens the dialog");
    let save_as = |cx: &mut TestAppContext, name: &str| {
        click(cx, &fx, "workspace-save-new");
        assert!(
            find(cx, &fx, "workspace-name-input").is_some(),
            "the name field"
        );
        cx.update_window(fx.handle, |_, w, cx| w.input(name, cx))
            .unwrap();
        keys(cx, &fx, "enter");
    };
    save_as(cx, "Docs");
    assert!(
        find(cx, &fx, "workspace-save-form").is_none(),
        "back to the list"
    );
    assert_eq!(texts_under(cx, &fx, ("workspace-name", 0usize)), ["Docs"]);
    let meta = texts_under(cx, &fx, ("workspace-meta", 0usize)).concat();
    assert!(meta.starts_with("1 tab \u{b7} "), "{meta}");
    save_as(cx, "Other");
    save_as(cx, "Docs");
    assert!(
        find(cx, &fx, ("workspace-item", 2usize)).is_none(),
        "Docs updated, not added"
    );
    workspaces_surface(cx, &fx, "two workspaces");

    // Rename by the pencil and Enter; Escape cancels a rename only.
    let names = |cx: &mut TestAppContext| -> Vec<String> {
        (0..2usize)
            .flat_map(|i| texts_under(cx, &fx, ("workspace-name", i)))
            .collect()
    };
    let docs = names(cx).iter().position(|n| n == "Docs").unwrap();
    click(cx, &fx, ("workspace-rename-button", docs));
    assert!(find(cx, &fx, ("workspace-rename", docs)).is_some());
    keys(cx, &fx, "ctrl-a");
    cx.update_window(fx.handle, |_, w, cx| w.input("Pictures and Documents", cx))
        .unwrap();
    keys(cx, &fx, "enter");
    assert!(find(cx, &fx, ("workspace-rename", docs)).is_none());
    assert!(
        names(cx).contains(&"Pictures and Documents".to_string()),
        "{:?}",
        names(cx)
    );
    click(cx, &fx, ("workspace-rename-button", 0usize));
    keys(cx, &fx, "escape");
    assert!(open(cx), "Escape ends the rename, not the dialog");
    assert!(find(cx, &fx, ("workspace-rename", 0usize)).is_none());

    // Escape from the save form goes back to the list.
    click(cx, &fx, "workspace-save-new");
    keys(cx, &fx, "escape");
    assert!(open(cx) && find(cx, &fx, "workspace-save-form").is_none());

    let other = names(cx).iter().position(|n| n == "Other").unwrap();
    click(cx, &fx, ("workspace-delete", other));
    assert_eq!(names(cx), ["Pictures and Documents"]);
    workspaces_surface(cx, &fx, "one workspace");
    keys(cx, &fx, "escape");
    assert!(!open(cx), "Escape on the list closes the dialog");

    // A click on a row brings its two panes back and closes the dialog.
    run(cx, &fx, CommandId::ToggleDualPane);
    assert_eq!(pane_count(cx, &fx), 1);
    run(cx, &fx, CommandId::ManageWorkspaces);
    click(cx, &fx, ("workspace-info", 0usize));
    assert!(!open(cx));
    assert_eq!(pane_count(cx, &fx), 2, "the saved layout is back");
    assert_eq!(tab_texts(cx, &fx, 0), ["Pictures", "Documents"]);
}

/// `pane-tabs.spec.ts` "single-pane tabs cannot be renamed by double-click";
/// Escape in the field keeps the old title.
#[gpui_kit::test]
fn only_a_split_tab_renames_and_escape_keeps_its_title(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    run(cx, &fx, CommandId::NewTab);
    cx.update_window(fx.handle, |_, w, cx| w.double_click(("tab", 0usize), cx))
        .unwrap();
    settle(cx, &fx);
    assert!(find(cx, &fx, "tab-rename-input").is_none());

    split_pictures_documents(cx, &fx);
    let i = active_index(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| w.double_click(("tab", i), cx))
        .unwrap();
    settle(cx, &fx);
    assert!(find(cx, &fx, "tab-rename-input").is_some());
    cx.update_window(fx.handle, |_, w, cx| w.input("Discarded", cx))
        .unwrap();
    keys(cx, &fx, "escape");
    assert!(find(cx, &fx, "tab-rename-input").is_none());
    assert_eq!(tab_texts(cx, &fx, i), ["Pictures", "Documents"]);
}

fn right_click_at(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>) {
    input(
        cx,
        fx,
        MouseDownEvent {
            button: MouseButton::Right,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    input(
        cx,
        fx,
        MouseUpEvent {
            button: MouseButton::Right,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input(),
    );
}

/// Polish #12 (PS-12b), `WindowTabMenu.svelte`: the tab menu opens at the
/// pointer, kept 8px inside the window, at least 190px wide with 13px rows
/// padded 6/10; Reopen Closed Tab is disabled with nothing to reopen; the
/// arrow keys move through the enabled rows (wrapping), Enter runs one and
/// Escape closes it.
#[gpui_kit::test]
fn the_tab_menu_is_the_webviews_own_menu(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    open_tabs(cx, &fx, 3);
    let at = tab(cx, &fx, 0).center();
    right_click_at(cx, &fx, at);
    let menu = find(cx, &fx, "tab-menu").expect("the tab menu");
    assert!((menu.left() - at.x).abs() <= px(1.), "{menu:?} at {at:?}");
    assert!((menu.top() - at.y).abs() <= px(1.));
    assert!(menu.size.width >= px(190.));
    let menu_id = ElementId::from(SharedString::from("tab-menu"));
    let labels: Vec<String> = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| t.visible() && t.path().contains(&menu_id))
                .map(|t| t.text().to_string())
                .collect()
        })
        .unwrap();
    assert_eq!(
        labels,
        [
            "Close",
            "Close Others",
            "Close to the Right",
            "Duplicate",
            "Reopen Closed Tab"
        ]
    );
    let row = find(cx, &fx, ("tab-menu-item", 0usize)).unwrap();
    // 13px type at the body's 1.5 line height (`font: inherit`), 6px
    // above and below: 31.5px.
    assert!((row.size.height - px(31.5)).abs() <= px(0.5), "{row:?}");
    assert!(
        (row.left() - menu.left() - px(5.)).abs() <= px(0.5),
        "4px padding + 1px border"
    );
    // Reopen is disabled: a click on it does nothing.
    cx.update_window(fx.handle, |_, w, cx| w.click(("tab-menu-item", 4usize), cx))
        .unwrap();
    settle(cx, &fx);
    assert!(
        find(cx, &fx, "tab-menu").is_some(),
        "a disabled row stays open"
    );
    // Up from Close wraps to Duplicate (Reopen is skipped); Enter runs it.
    keys(cx, &fx, "up");
    keys(cx, &fx, "enter");
    assert!(find(cx, &fx, "tab-menu").is_none());
    assert_eq!(tab_ids(cx, &fx).len(), 4, "Duplicate ran");
    assert_eq!(active_index(cx, &fx), 1, "right after the clicked tab");

    let at = tab(cx, &fx, 0).center();
    right_click_at(cx, &fx, at);
    keys(cx, &fx, "escape");
    assert!(find(cx, &fx, "tab-menu").is_none());
    assert_eq!(tab_ids(cx, &fx).len(), 4);

    // Near the window's right edge it stays 8px inside.
    let fx = fixture(cx, 1200.);
    open_tabs(cx, &fx, 12);
    let t = tab(cx, &fx, 11);
    let at = point(t.right() - px(4.), t.center().y);
    right_click_at(cx, &fx, at);
    let menu = find(cx, &fx, "tab-menu").expect("the tab menu");
    let width = window_width(cx, &fx);
    assert!(
        at.x + menu.size.width > width,
        "the pointer is near the edge: {at:?} {menu:?} {width:?}"
    );
    assert!((width - menu.right() - px(8.)).abs() <= px(1.), "{menu:?}");
}

/// `window-tab-actions.ts` `duplicateTab`: a copy of the whole pane layout.
#[gpui_kit::test]
fn duplicating_a_split_tab_copies_its_layout(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    split_pictures_documents(cx, &fx);
    tab_menu(cx, &fx, 0, "Duplicate");
    assert_eq!(tab_ids(cx, &fx).len(), 2);
    assert_eq!(active_index(cx, &fx), 1);
    assert_eq!(pane_count(cx, &fx), 2, "both panes");
    assert_eq!(tab_texts(cx, &fx, 1), ["Pictures", "Documents"]);
}

/// `pane-tabs.spec.ts` "the window has ONE tab strip; splitting adds panes,
/// not tabs", "directional split creates a third pane", "generic New Pane
/// command adds a pane": every split stays in the one tab.
#[gpui_kit::test]
fn splits_add_panes_to_the_tab_not_tabs(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    run(cx, &fx, CommandId::ToggleDualPane);
    assert_eq!((tab_ids(cx, &fx).len(), pane_count(cx, &fx)), (1, 2));
    keys(cx, &fx, "cmd-alt-;");
    assert_eq!((tab_ids(cx, &fx).len(), pane_count(cx, &fx)), (1, 3));
    let below = fx.ws.read_with(cx, |ws, _| {
        let tab = ws.workspace().active_tab();
        let rects = tab.root.rects();
        rects.iter().find(|r| r.0 == tab.active).map(|r| r.2 > 0.01)
    });
    assert_eq!(below, Some(true), "Split Down puts the new pane below");
    run(cx, &fx, CommandId::NewPane);
    assert_eq!((tab_ids(cx, &fx).len(), pane_count(cx, &fx)), (1, 4));
}

/// Layout invariants for the tab context menu: its rows stay inside it, do
/// not overlap, and the menu stays inside the window at every width and zoom.
#[gpui_kit::test]
fn the_tab_menu_holds_its_layout_invariants(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    open_tabs(cx, &fx, 3);
    for zoom in [100., 150., 50.] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom));
        // 280px leaves the strip no tab to right-click.
        for width in [360., 480., 640., 900., 1280., 1920.] {
            cx.simulate_window_resize(fx.handle, size(px(width), px(720.)));
            settle(cx, &fx);
            cx.update_window(fx.handle, |_, w, cx| w.right_click(("tab", 2usize), cx))
                .unwrap();
            settle(cx, &fx);
            let context = format!("tab menu, zoom {zoom}%, window {width}px");
            assert!(find(cx, &fx, "tab-menu").is_some(), "{context}: opens");
            let (surface, menu, window) = cx
                .update_window(fx.handle, |_, w, _| {
                    let menu = w.find("tab-menu").bounds();
                    let surface = common::layout::collect(
                        w,
                        "tab menu",
                        &["tab-menu"],
                        common::layout::Rect::of(menu),
                        common::layout::Axis::Y,
                        |id| {
                            id.starts_with("tab-menu-item")
                                .then_some(common::layout::Role::Item)
                        },
                    );
                    (surface, menu, w.viewport_size())
                })
                .unwrap();
            assert!(
                surface
                    .nodes
                    .iter()
                    .filter(|n| n.role == common::layout::Role::Item)
                    .count()
                    >= 5,
                "{context}: the menu rows"
            );
            common::layout::assert_clean(&surface, &context);
            assert!(
                menu.left() >= px(0.)
                    && menu.top() >= px(0.)
                    && menu.right() <= window.width
                    && menu.bottom() <= window.height,
                "{context}: {menu:?} inside {window:?}"
            );
            keys(cx, &fx, "escape");
        }
    }
}

/// Layout invariants for the edge fades: inside the tab viewport, apart,
/// at every width and zoom, scrolled to either end and between them.
#[gpui_kit::test]
fn the_edge_fades_hold_their_layout_invariants(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    open_tabs(cx, &fx, 3);
    for _ in 3..60 {
        run(cx, &fx, CommandId::NewTab);
    }
    for zoom in [100., 150., 50.] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom));
        for width in [480., 680., 900., 1280.] {
            cx.simulate_window_resize(fx.handle, size(px(width), px(720.)));
            settle(cx, &fx);
            for step in ["end", "first", "between"] {
                match step {
                    "first" => keys(cx, &fx, "ctrl-tab"),
                    "between" if find(cx, &fx, "tab-scroll-right").is_some() => {
                        cx.update_window(fx.handle, |_, w, cx| w.click("tab-scroll-right", cx))
                            .unwrap();
                        settle(cx, &fx);
                    }
                    _ => {}
                }
                let context = format!("edge fades {step}, zoom {zoom}%, window {width}px");
                let surface = cx
                    .update_window(fx.handle, |_, w, _| {
                        let view = w.find("tab-viewport").bounds();
                        common::layout::collect(
                            w,
                            "edge fades",
                            &["tab-fade-start", "tab-fade-end"],
                            common::layout::Rect::of(view),
                            common::layout::Axis::X,
                            |id| {
                                id.starts_with("tab-fade-")
                                    .then_some(common::layout::Role::Item)
                            },
                        )
                    })
                    .unwrap();
                // 60 tabs overflow any strip under 1800 design px.
                if f64::from(width) * 100. / zoom <= 1800. {
                    assert!(!surface.nodes.is_empty(), "{context}: the strip fades");
                }
                common::layout::assert_clean(&surface, &context);
            }
            keys(cx, &fx, "ctrl-shift-tab");
        }
    }
}

/// Layout invariants for the split tab's rename field: it stays inside its
/// tab, with its text, at every width and zoom.
#[gpui_kit::test]
fn the_tab_rename_input_holds_its_layout_invariants(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    split_pictures_documents(cx, &fx);
    for zoom in [100., 150., 50.] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom));
        for width in [280., 360., 480., 640., 900., 1280., 1920.] {
            cx.simulate_window_resize(fx.handle, size(px(width), px(720.)));
            settle(cx, &fx);
            cx.update_window(fx.handle, |_, w, cx| w.double_click(("tab", 0usize), cx))
                .unwrap();
            settle(cx, &fx);
            let context = format!("tab rename, zoom {zoom}%, window {width}px");
            let surface = cx
                .update_window(fx.handle, |_, w, _| {
                    let tab = w.find(("tab", 0usize)).bounds();
                    common::layout::collect(
                        w,
                        "tab rename",
                        &["tab-rename-input"],
                        common::layout::Rect::of(tab),
                        common::layout::Axis::X,
                        |id| match id {
                            "tab-rename-input" => Some(common::layout::Role::Item),
                            // `KIT-3`: the field's own frame inside it.
                            "tab-rename-field" => Some(common::layout::Role::Part),
                            _ => None,
                        },
                    )
                })
                .unwrap();
            assert_eq!(
                surface.nodes.len(),
                2,
                "{context}: the rename field and its frame"
            );
            common::layout::assert_clean(&surface, &context);
            // `.tab-rename-input`: 2px/6px padding round a 12px line at CSS
            // `normal`, a 1px edge: about 20.5px, spanning its slot.
            let (slot, frame) = cx
                .update_window(fx.handle, |_, w, _| {
                    (
                        w.find("tab-rename-input").bounds(),
                        w.find("tab-rename-field").bounds(),
                    )
                })
                .unwrap();
            let want = (4. + 12. * 1.2109375 + 2.) * zoom as f32 / 100.;
            assert!(
                (f32::from(frame.size.height) - want).abs() <= 2.0,
                "{context}: {frame:?} is the CSS box ({want}px tall)"
            );
            assert_eq!(
                frame.size.width, slot.size.width,
                "{context}: spans its slot"
            );
            keys(cx, &fx, "escape");
        }
    }
}

/// `WindowTabMenu.svelte` closes on `blur` and `resize`, never when the
/// window takes the keyboard. GPUI runs its bounds observers on every
/// activation change too, and on Wayland a right press on a window without
/// the keyboard is followed by `wl_keyboard.enter`: the menu that press
/// opened must survive it. A real resize and a blur still close it.
#[gpui_kit::test]
fn the_tab_menu_survives_the_window_taking_focus(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    open_tabs(cx, &fx, 3);
    let active = |cx: &mut TestAppContext| {
        cx.update_window(fx.handle, |_, w, _| w.is_window_active())
            .unwrap()
    };
    assert!(!active(cx), "a headless window starts without the keyboard");
    let at = tab(cx, &fx, 0).center();
    right_click_at(cx, &fx, at);
    assert!(find(cx, &fx, "tab-menu").is_some(), "the tab menu");
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    settle(cx, &fx);
    assert!(active(cx));
    assert!(
        find(cx, &fx, "tab-menu").is_some(),
        "the window taking the keyboard is not a resize"
    );

    gpui_kit::VisualTestContext::from_window(fx.handle, cx)
        .simulate_resize(size(px(1100.), px(720.)));
    settle(cx, &fx);
    assert!(find(cx, &fx, "tab-menu").is_none(), "a resize closes it");

    let at = tab(cx, &fx, 0).center();
    right_click_at(cx, &fx, at);
    assert!(find(cx, &fx, "tab-menu").is_some());
    gpui_kit::VisualTestContext::from_window(fx.handle, cx).deactivate_window();
    settle(cx, &fx);
    assert!(find(cx, &fx, "tab-menu").is_none(), "a blur closes it");
}

/// `WindowTabBar.svelte`: closing the tab that made the strip overflow
/// keeps the strip clipped while it shrinks out (the outro tab still
/// overflows), so New tab and tab search only ride in from where they
/// stood; they never jump right first.
#[gpui_kit::test]
fn closing_the_overflowing_tab_keeps_the_controls_in_place(cx: &mut TestAppContext) {
    let fx = fixture(cx, 680.);
    open_tabs(cx, &fx, 3);
    let mut n = 3;
    while find(cx, &fx, "tab-fade-start").is_none() {
        run(cx, &fx, CommandId::NewTab);
        n += 1;
        assert!(n < 60, "never overflowed");
    }
    let controls = |cx: &mut TestAppContext| {
        (
            find(cx, &fx, "new-tab").expect("new tab").left(),
            find(cx, &fx, "tab-search-button").map(|b| b.left()),
        )
    };
    let before = controls(cx);
    cx.update(|cx| cx.set_reduce_motion(false));
    run(cx, &fx, CommandId::CloseTab);
    assert!(
        find(cx, &fx, "tab-fade-start").is_none(),
        "the strip now fits"
    );
    for ms in [0u64, 16, 16, 16, 16, 16, 16, 100] {
        frame(cx, &fx, ms);
        let now = controls(cx);
        assert!(
            now.0 <= before.0 + px(0.5)
                && now.1.zip(before.1).is_none_or(|(a, b)| a <= b + px(0.5)),
            "after {ms}ms the controls moved right: {now:?} from {before:?}"
        );
    }
}

/// PIX-2(g) (`TitleBar.svelte`: `.spacer { flex: 1; min-width: 32px }` in
/// `.tab-room`): an overflowing strip leaves 32px after its last control,
/// a free strip to drag the window by, then `.window-controls`'s 4px
/// margin. The shell
/// kept the 16px of the `max-width: 500px` query, so at 900px and 140% its
/// arrow, New tab and search sat ~20px right of the WebView's
/// (tabs-overflow-fade-end: x764/808/856 against 745/790/834).
#[gpui_kit::test]
fn an_overflowing_strip_keeps_the_webviews_32px_drag_room(cx: &mut TestAppContext) {
    let fx = fixture(cx, 900.);
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 140.));
    open_tabs(cx, &fx, 40);
    let search = find(cx, &fx, "tab-search-button").expect("the search button");
    let controls = find(cx, &fx, "window-controls").expect("the window controls");
    let room = f32::from(controls.left() - search.right()) / 1.4;
    assert!(
        (room - 36.).abs() <= 1.,
        "{room} design px between the strip's controls and the window's"
    );
    // `@media (max-width: 500px) { .spacer { min-width: 16px } }`, on the
    // window's width.
    cx.simulate_window_resize(fx.handle, size(px(480.), px(720.)));
    settle(cx, &fx);
    let search = find(cx, &fx, "tab-search-button").expect("the search button");
    let controls = find(cx, &fx, "window-controls").expect("the window controls");
    let room = f32::from(controls.left() - search.right()) / 1.4;
    assert!(
        (room - 20.).abs() <= 1.,
        "{room} design px in a 480px window"
    );
}

/// The control holding the keyboard, by the ring it draws: its element's
/// id (debug form).
fn ringed(cx: &mut TestAppContext, fx: &Fixture) -> Option<String> {
    use gpui_kit::test::TestQueryExt as _;
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        let rings: Vec<Vec<String>> = w
            .elements()
            .into_iter()
            .filter(|e| format!("{:?}", e.path().last()).contains("control-ring"))
            .map(|e| e.path().iter().map(|id| format!("{id:?}")).collect())
            .collect();
        assert!(rings.len() <= 1, "one ring at a time: {rings:?}");
        rings.into_iter().next().map(|p| p[p.len() - 2].clone())
    })
    .unwrap()
}

/// RN-7 / DV-TAB-1 (`WindowTabBar.svelte`): the strip's scroll arrows are
/// `<button>`s, the start one ahead of the tabs and the end one after
/// them, before New tab, each drawing its ring while it is shown (a
/// disabled button is no stop). Enter scrolls the strip and leaves the
/// selection.
#[gpui_kit::test]
fn the_tab_scroll_arrows_are_tab_stops_around_the_tabs(cx: &mut TestAppContext) {
    let fx = fixture(cx, 680.);
    open_tabs(cx, &fx, 60);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    cx.update_window(fx.handle, |_, w, cx| w.click("tab-scroll-left", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(find(cx, &fx, "tab-scroll-right").is_some(), "both shown");
    let (left, right, new_tab) = (
        r#"Name("tab-scroll-left")"#,
        r#"Name("tab-scroll-right")"#,
        r#"Name("new-tab")"#,
    );
    let mut order: Vec<String> = Vec::new();
    for _ in 0..200 {
        keys(cx, &fx, "tab");
        let Some(id) = ringed(cx, &fx) else { continue };
        if order.is_empty() && id != left {
            continue;
        }
        order.push(id.clone());
        if id == new_tab {
            break;
        }
    }
    assert_eq!(order.first().map(String::as_str), Some(left), "{order:?}");
    assert!(
        order[1].contains(r#"NamedInteger("tab", 0)"#),
        "the start arrow, then the first tab: {order:?}"
    );
    let n = order.len();
    assert_eq!(
        order[n - 2],
        right,
        "the end arrow, then New tab: {order:?}"
    );
    assert_eq!(order[n - 1], new_tab);
    assert_eq!(n, 60 + 3, "every tab between the arrows: {order:?}");
    // Enter on the start arrow scrolls the strip, not the selection.
    for _ in 0..120 {
        if ringed(cx, &fx).as_deref() == Some(left) {
            break;
        }
        keys(cx, &fx, "shift-tab");
    }
    assert_eq!(ringed(cx, &fx).as_deref(), Some(left));
    let before = tab(cx, &fx, 59).left();
    keys(cx, &fx, "enter");
    assert!(
        tab(cx, &fx, 59).left() > before,
        "Enter scrolled the strip back"
    );
    assert_eq!(active_index(cx, &fx), 59, "selection unchanged");
    assert_eq!(ringed(cx, &fx).as_deref(), Some(left), "it keeps the ring");
}

/// PIX-3(g) residual (`tabs-crowded`: the active title faded out one
/// letter early, 'parity-fix' against 'parity-fixt'): `.tab-close {
/// margin-left: -4px }` (`window-tab-bar.css`) pulls the active tab's
/// close button 4px into the 8px gap, so its title takes those 4px. The
/// shell kept the whole gap. No layout overrides the margin.
#[gpui_kit::test]
fn the_active_close_button_sits_4px_from_its_title(cx: &mut TestAppContext) {
    for zoom in [100f32, 140.] {
        let fx = fixture(cx, 900.);
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        open_tabs(cx, &fx, 10);
        let active = active_index(cx, &fx);
        let z = zoom / 100.;
        let tab_a = tab(cx, &fx, active);
        let title = find(cx, &fx, ("tab-title", active)).expect("active title");
        let close = find(cx, &fx, ("tab-close", active)).expect("active close");
        let gap = f32::from(close.left() - title.right()) / z;
        assert!(
            (gap - 4.).abs() <= 0.75,
            "{zoom}%: close {gap} design px after the title"
        );
        let end = f32::from(tab_a.right() - close.right()) / z;
        assert!(
            (end - 5.).abs() <= 0.75,
            "{zoom}%: close {end}px from the end"
        );
    }
}

/// PIX-3(g) (`tabs-crowded`, run 2026-12-14-041742: ten tabs at 900px and
/// 140%). `tabRoomAtFloor` gives the tabs the room box less the spacer's
/// 32px, the strip's 12px padding, New tab's share (`.tab-area`'s 1px gap,
/// its 4px margin and 30px) and the search's (the gap and 30px); the
/// strip's bleed overhangs New tab and takes none. The shell kept 15px of
/// bleed and 4px gaps, so its crowded tabs were narrower and New tab and
/// the search sat 24px and 21px left of the WebView's.
#[gpui_kit::test]
fn a_crowded_strip_takes_the_webviews_room(cx: &mut TestAppContext) {
    let fx = fixture(cx, 900.);
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 140.));
    open_tabs(cx, &fx, 10);
    let design = |p: Pixels| f32::from(p) / 1.4;
    let last = tab(cx, &fx, 9);
    let new_tab = find(cx, &fx, "new-tab").expect("New tab");
    let search = find(cx, &fx, "tab-search-button").expect("the search button");
    let controls = find(cx, &fx, "window-controls").expect("the window controls");
    assert!(
        find(cx, &fx, "tab-fade-end").is_none() && find(cx, &fx, "tab-fade-start").is_none(),
        "ten tabs fit: the strip does not scroll"
    );
    let gaps = [
        (
            "the last tab to New tab",
            design(new_tab.left() - last.right()),
            5.,
        ),
        (
            "New tab to the search",
            design(search.left() - new_tab.right()),
            1.,
        ),
        // The spacer's 32px and the controls' 4px margin.
        (
            "the search to the controls",
            design(controls.left() - search.right()),
            36.,
        ),
    ];
    for (what, got, want) in gaps {
        assert!(
            (got - want).abs() <= 1.,
            "{what}: {got} design px, the WebView's {want}"
        );
    }
    // `tabs-overflow-fade-start` (forty tabs): the overflowing scroller
    // still overhangs New tab by the bleed, the list carrying it as its end
    // padding, so the revealed newest tab ends where the crowded strip's
    // last did (WebView: x762, + at 790 in both scenes; the shell's sat
    // 24px left with 40px before +).
    for _ in 10..40 {
        run(cx, &fx, CommandId::NewTab);
    }
    settle(cx, &fx);
    let i = active_index(cx, &fx);
    let active = tab(cx, &fx, i);
    let moved = find(cx, &fx, "new-tab").expect("New tab");
    assert!(find(cx, &fx, "tab-fade-start").is_some(), "it overflows");
    assert!(find(cx, &fx, "tab-fade-end").is_none(), "at its end");
    assert!(
        (f32::from(moved.left() - new_tab.left())).abs() <= 1.,
        "New tab stays put: {moved:?} vs {new_tab:?}"
    );
    let gap = design(moved.left() - active.right());
    assert!(
        (gap - 5.).abs() <= 1.,
        "the newest tab to New tab: {gap} design px, the WebView's 5"
    );
}

/// `floating-islands.spec.ts` (#1734, #1785): a narrow window gives the band
/// before the first tab back to its tabs, so the first tab's foot reaches
/// into the surface's top-left corner, which narrows to end where the foot
/// begins; a wide window keeps the band and the whole corner.
#[gpui_kit::test]
fn a_narrow_window_gives_the_band_before_the_first_tab_back(cx: &mut TestAppContext) {
    use explorer_gpui::domain::island_seam::{painted_stroke, TAB_FILLET};
    use explorer_gpui::domain::layout::FLOATING_ISLANDS_ID;
    use explorer_gpui::domain::tab_strip::TAB_ICON_ONLY_BELOW;
    // (window width, theme, narrow): 530px holds four tabs that stay
    // readable but lack their comfortable width.
    for (width, theme, narrow) in [
        (530., "light", true),
        (530., "dark", true),
        (1200., "light", false),
    ] {
        let case = format!("{width}px {theme}");
        let fx = fixture(cx, width);
        cx.update(|cx| {
            AppState::update_settings(cx, |s| {
                s.layout_theme = FLOATING_ISLANDS_ID.into();
                s.theme = theme.into();
            });
        });
        settle(cx, &fx);
        open_tabs(cx, &fx, 4);
        cx.update_window(fx.handle, |_, w, cx| w.click(("tab", 0usize), cx))
            .unwrap();
        settle(cx, &fx);
        let tabs: Vec<Bounds<Pixels>> = (0..4).map(|i| tab(cx, &fx, i)).collect();
        let first = f32::from(tabs[0].left());
        assert!(
            f32::from(tabs[3].right()) <= width,
            "{case}: the strip does not overflow"
        );
        for t in &tabs[1..] {
            assert!(
                f32::from(t.size.width) > TAB_ICON_ONLY_BELOW,
                "{case}: no icon-only tabs"
            );
        }
        let row = find(cx, &fx, "title-row").expect("title-row");
        let lt = cx
            .update_window(fx.handle, |_, w, cx| ui::layout::tokens(w, cx))
            .unwrap();
        let (_, device) = painted_quads(cx, &fx);
        let seam = cx.read_entity(&fx.ws, |ws, _| ws.seam(&lt.tab, 1.0, device, row));
        let raster = seam.rasterize(device, painted_stroke(device));
        // Where a whole corner's pocket of strip shade would be: 3px in from
        // the window edge and 3px below the base.
        let corner = raster.at((3. * device) as u32, ((seam.base + 3.) * device) as u32);
        if narrow {
            // The strip starts before the 30px that clears the corner, and
            // the foot reaches into the corner, which shows the surface.
            assert!(first < 30., "{case}: strip start {first}");
            assert!(
                first - TAB_FILLET < TAB_FILLET,
                "{case}: the foot reaches into the corner"
            );
            assert_eq!(corner.3, 0, "{case}: the narrowed corner shows the surface");
        } else {
            assert!(first >= 30., "{case}: the band is kept: {first}");
            assert_eq!(
                corner, seam.shade,
                "{case}: the whole corner shows the strip shade"
            );
        }
    }
}

//! Layout themes (#2022): each region's box as the layout's stylesheet
//! places it, read from the laid-out window, and the commands that switch
//! layouts. The token values come from `src/lib/layouts/*.css` through
//! `domain::layout`; these tests check the shell draws them: Floating
//! Islands' gaps, insets and rounded, shadowed islands at every zoom and
//! in a narrow window, its split panes and terminal island, and Default's
//! flush single surface.
#![cfg(not(target_os = "macos"))]

use crate::common;

use std::fs;
use std::rc::Rc;

use common::paint::painted_quads;
use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::layout::{DEFAULT_ID, FLOATING_ISLANDS_ID, TERMINAL_ID};
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Pixels, Point, Quad,
    SharedString, TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

/// A `width` x 720 window in `layout`, without window controls (so one tab
/// hides the title row, as in the parity scenes).
fn fixture(cx: &mut TestAppContext, width: f32, layout: &str) -> Fixture {
    fixture_with(cx, width, layout, |_| {})
}

/// [`fixture`] with more settings.
fn fixture_with(
    cx: &mut TestAppContext,
    width: f32,
    layout: &str,
    more: impl FnOnce(&mut explorer_gpui::domain::settings::Settings) + 'static,
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    for d in ["Documents", "Pictures"] {
        fs::create_dir_all(root.join(d)).unwrap();
    }
    for f in ["notes.md", "report.pdf"] {
        fs::write(root.join(f), "x").unwrap();
    }
    let start = explorer_gpui::domain::wire::to_wire(&root);
    let layout = layout.to_string();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.settings.new_tab_home = false;
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.settings.layout_theme = layout;
        state.settings.show_window_controls = false;
        state.settings.show_status_bar = true;
        more(&mut state.settings);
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
        handle,
        ws,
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

fn find(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> Option<Bounds<Pixels>> {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

fn get(cx: &mut TestAppContext, fx: &Fixture, id: &'static str) -> Bounds<Pixels> {
    find(cx, fx, id).unwrap_or_else(|| panic!("{id} drawn"))
}

fn window_size(cx: &mut TestAppContext, fx: &Fixture) -> gpui_kit::Size<Pixels> {
    cx.update_window(fx.handle, |_, w, _| w.viewport_size())
        .unwrap()
}

fn type_text(cx: &mut TestAppContext, fx: &Fixture, text: &str) {
    cx.update_window(fx.handle, |_, w, cx| w.input(text, cx))
        .unwrap();
    settle(cx, fx);
}

fn set_zoom(cx: &mut TestAppContext, fx: &Fixture, zoom: u32) {
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
    settle(cx, fx);
}

fn layout_setting(cx: &mut TestAppContext) -> String {
    cx.read(|cx| AppState::get(cx).settings.layout_theme.clone())
}

/// Lengths agree to a quarter pixel (layout rounds to device pixels).
fn near(a: Pixels, b: f32) -> bool {
    (f32::from(a) - b).abs() <= 0.5
}

/// An island's box as painted: GPUI paints its fill and its border as two
/// quads with its bounds. The top-left radius and the top border width, in
/// window pixels, and whether the border has a colour.
fn island_box(quads: &[Quad], scale: f32, b: Bounds<Pixels>) -> Option<(f32, f32, bool)> {
    let device = |v: Pixels| (f32::from(v) * scale).round();
    let mine: Vec<&Quad> = quads
        .iter()
        .filter(|q| {
            q.bounds.origin.x.0.round() == device(b.origin.x)
                && q.bounds.origin.y.0.round() == device(b.origin.y)
                && q.bounds.size.width.0.round() == device(b.size.width)
                && q.bounds.size.height.0.round() == device(b.size.height)
        })
        .collect();
    // Topmost first: the island's own box, over anything under it.
    let fill = mine.iter().rev().find(|q| !q.background.is_transparent())?;
    let border = mine.iter().rev().find(|q| q.border_widths.top.0 > 0.0);
    Some((
        fill.corner_radii.top_left.0 / scale,
        border.map(|q| q.border_widths.top.0 / scale).unwrap_or(0.0),
        border.is_some_and(|q| !q.border_color.is_transparent()),
    ))
}

fn quads(cx: &mut TestAppContext, fx: &Fixture) -> (Vec<Quad>, f32) {
    painted_quads(cx, fx.handle)
}

/// `floating-islands.css`: islands 6px from the window's sides, 8px below
/// its top and from each other, 4px above an 18px status bar; each a 14px
/// rounded box with a 1px border, at 100% and 140% zoom and in a narrow
/// window.
#[gpui_kit::test]
fn floating_islands_places_each_region_as_an_island(cx: &mut TestAppContext) {
    for (width, zooms) in [(1200., [100, 140]), (700., [100, 140])] {
        let fx = fixture(cx, width, FLOATING_ISLANDS_ID);
        for zoom in zooms {
            set_zoom(cx, &fx, zoom);
            let z = zoom as f32 / 100.0;
            let ctx = format!("{width}px at {zoom}%");
            let win = window_size(cx, &fx);
            let sidebar = get(cx, &fx, "sidebar-container");
            let panes = get(cx, &fx, "pane-column");
            let status = get(cx, &fx, "status-bar");
            assert!(
                near(sidebar.left(), 6.0 * z),
                "{ctx}: sidebar inset {sidebar:?}"
            );
            assert!(
                near(sidebar.top(), 8.0 * z),
                "{ctx}: islands below the top {sidebar:?}"
            );
            assert!(
                near(panes.left() - sidebar.right(), 8.0 * z),
                "{ctx}: the gap between islands, {:?}",
                panes.left() - sidebar.right()
            );
            assert!(
                near(win.width - panes.right(), 6.0 * z),
                "{ctx}: the pane island's right inset"
            );
            assert!(
                near(panes.top(), f32::from(sidebar.top())),
                "{ctx}: tops align"
            );
            assert!(
                near(status.top() - panes.bottom(), 4.0 * z),
                "{ctx}: 4px above the status bar"
            );
            assert!(
                near(status.size.height, 18.0 * z),
                "{ctx}: an 18px status bar"
            );
            assert!(
                near(win.height - status.bottom(), 0.0),
                "{ctx}: status bar at the bottom"
            );

            // Each island's box: rounded 14px, a 1px border, shadows (a
            // quad cannot show them; their presence is the box's shadow
            // list, checked through its painted quad's corner and border).
            let (painted, scale) = quads(cx, &fx);
            let (r, bw, stroked) = island_box(&painted, scale, panes)
                .unwrap_or_else(|| panic!("{ctx}: the pane island paints its box"));
            assert!((r - 14.0 * z).abs() < 0.01, "{ctx}: radius {r}");
            // GPUI snaps a border to whole device pixels.
            let device = (z * scale).round() / scale;
            assert!((bw - device).abs() < 0.01, "{ctx}: border {bw}");
            assert!(stroked, "{ctx}: border colour");
            // The sidebar lies on the window body, with no box (#2634).
            assert!(island_box(&painted, scale, sidebar).is_none(), "{ctx}");
        }
    }
}

/// Default is one flush surface: no gaps, no insets, square corners.
/// Inside an island nothing paints into its rounded corners (the
/// navigation bar is the layout's transparent toolbar), and the sidebar's
/// resize handle is the gutter (#1925): no line at rest, the strip across
/// the gap stopping the radius short of the ends, its grip centred in the
/// gap.
#[gpui_kit::test]
fn islands_keep_their_corners_and_gutters_clear(cx: &mut TestAppContext) {
    use common::paint::top_paint;
    use gpui_kit::point;
    let fx = fixture(cx, 1200., FLOATING_ISLANDS_ID);
    let sidebar = get(cx, &fx, "sidebar-container");
    let panes = get(cx, &fx, "pane-column");
    let (painted, scale) = quads(cx, &fx);
    let at = |x: Pixels, y: Pixels| top_paint(&painted, scale, point(f32::from(x), f32::from(y)));
    // The pane island's top-left corner shows the window body, as the gap
    // beside it does.
    assert_eq!(
        at(panes.left() + px(1.5), panes.top() + px(1.5)),
        at(panes.left() - px(1.5), panes.top() + px(1.5)),
        "the pane island's corner is clear"
    );
    // Nothing marks the sidebar's right edge, as nothing does its left.
    let mid = sidebar.center().y;
    assert_eq!(
        at(sidebar.right() - px(0.5), mid),
        at(sidebar.left() + px(0.5), mid),
        "no resize line at rest"
    );
    // Placed, as in the browser, from the sidebar's box: 8px
    // (`--resize-outward: var(--layout-gap)`) past it, 14px short of its
    // ends, the grip 2.5px in from the strip's end.
    let strip = get(cx, &fx, "sidebar-resize");
    let (right, top, bottom) = (sidebar.right(), sidebar.top(), sidebar.bottom());
    assert!(
        near(strip.right() - right, 8.0),
        "the strip reaches across the gap: {strip:?}"
    );
    assert!(
        near(strip.top() - top, 14.0),
        "it stops the radius short of the top"
    );
    assert!(near(bottom - strip.bottom(), 14.0), "and of the bottom");
    let grip = get(cx, &fx, "sidebar-resize-line");
    assert!(near(grip.size.width, 3.0), "a 3px grip");
    assert!(
        near(strip.right() - grip.right(), 2.5),
        "in the gap: {grip:?}"
    );
}

/// Every island's four corners show what lies outside it (the window body),
/// not a child's square fill (GPUI cannot clip children to rounded
/// corners): the panes, the preview and the terminal, at
/// 100% and 140%. Its terminal is sized as CSS `border-box` (its outline
/// counts in its height), and the split gutter draws no divider line.
#[gpui_kit::test]
fn every_island_keeps_its_four_corners_clear(cx: &mut TestAppContext) {
    use gpui_kit::point;
    for zoom in [100, 140] {
        for scenario in ["split and terminal", "preview"] {
            let fx = fixture(cx, 1200., FLOATING_ISLANDS_ID);
            set_zoom(cx, &fx, zoom);
            let mut islands = Vec::new();
            if scenario == "preview" {
                run(cx, &fx, CommandId::TogglePreviewPane);
                islands.push(("pane", get(cx, &fx, "pane-column")));
                islands.push(("preview", get(cx, &fx, "preview-dock")));
            } else {
                run(cx, &fx, CommandId::SplitRight);
                run(cx, &fx, CommandId::ToggleTerminal);
                islands.push(("first pane", get(cx, &fx, "pane-frame-1")));
                let second = find(cx, &fx, "pane-frame-2").expect("the second pane");
                islands.push(("second pane", second));
                let terminal = get(cx, &fx, "terminal-island");
                islands.push(("terminal", terminal));
                let height = cx.read(|cx| AppState::get(cx).settings.terminal_panel_height);
                assert!(
                    near(terminal.size.height, height * zoom as f32 / 100.0),
                    "{zoom}%: the terminal island is {height}px tall, outline included: {terminal:?}"
                );
            }
            let (painted, scale) = quads(cx, &fx);
            let at =
                |x: Pixels, y: Pixels| seen_at(&painted, scale, point(f32::from(x), f32::from(y)));
            let d = px(1.5);
            for (name, b) in &islands {
                for (corner, inside, outside) in [
                    (
                        "top-left",
                        (b.left() + d, b.top() + d),
                        (b.left() - d, b.top() + d),
                    ),
                    (
                        "top-right",
                        (b.right() - d, b.top() + d),
                        (b.right() + d, b.top() + d),
                    ),
                    (
                        "bottom-left",
                        (b.left() + d, b.bottom() - d),
                        (b.left() - d, b.bottom() - d),
                    ),
                    (
                        "bottom-right",
                        (b.right() - d, b.bottom() - d),
                        (b.right() + d, b.bottom() - d),
                    ),
                ] {
                    let (a, b) = (at(inside.0, inside.1), at(outside.0, outside.1));
                    assert!(
                        a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 0.01),
                        "{zoom}%, {scenario}: the {name} island's {corner} corner is clear: {a:?} vs {b:?}"
                    );
                }
            }
            if scenario != "preview" {
                // The gutter between the split panes is the window body, as
                // the gap beside the sidebar is: no divider line.
                let (a, b) = (islands[0].1, islands[1].1);
                let y = a.center().y;
                let side = get(cx, &fx, "sidebar-container");
                let (g, s) = (
                    at(a.right() + (b.left() - a.right()) / 2.0, y),
                    at(side.right() + (a.left() - side.right()) / 2.0, y),
                );
                assert!(
                    g.iter().zip(&s).all(|(x, y)| (x - y).abs() < 0.01),
                    "{zoom}%: no line in the split gutter: {g:?} vs {s:?}"
                );
            }
        }
    }
}

/// The colour the quads composite to at `p` (RGB, 0-1), solid fills and
/// horizontal gradients (`common::paint::colour_at`), painted in order over
/// black: what the eye sees where a child paints a
/// translucent or faded fill (an inactive split pane fades to 70%).
fn seen_at(quads: &[Quad], scale: f32, p: Point<f32>) -> [f32; 3] {
    let mut out = [0.0f32; 3];
    for q in quads {
        if let Some(c) = common::paint::colour_at(q, scale, p) {
            let c = c.to_rgb();
            for (o, v) in out.iter_mut().zip([c.r, c.g, c.b]) {
                *o = *o * (1.0 - c.a) + v * c.a;
            }
        }
    }
    out
}

/// The island seam cuts the selected tab's hole where the tab is: the
/// bounds it records span the tab, not its content box (an unpinned
/// absolute child sits after the tab's 12px padding, which drew the hole
/// 12px right of the tab's outline).
#[gpui_kit::test]
fn the_island_seam_follows_the_selected_tab(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., FLOATING_ISLANDS_ID);
    run(cx, &fx, CommandId::NewTab);
    run(cx, &fx, CommandId::NewTab);
    for zoom in [100, 140] {
        set_zoom(cx, &fx, zoom);
        let tab = get_tab(cx, &fx, 2);
        let seam = cx
            .read_entity(&fx.ws, |ws, _| ws.seam_tab_bounds())
            .expect("the seam records the selected tab");
        // All four edges match the active tab's border box (including the top
        // accent border, as `tabEl.getBoundingClientRect()` does).
        assert_eq!(seam, tab, "at {zoom}%");
    }
}

fn get_tab(cx: &mut TestAppContext, fx: &Fixture, i: usize) -> Bounds<Pixels> {
    find(cx, fx, ("tab", i)).unwrap_or_else(|| panic!("tab {i} drawn"))
}

#[gpui_kit::test]
fn the_default_layout_is_flush(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., DEFAULT_ID);
    let sidebar = get(cx, &fx, "sidebar-container");
    let panes = get(cx, &fx, "pane-column");
    let status = get(cx, &fx, "status-bar");
    assert!(near(sidebar.left(), 0.0) && near(sidebar.top(), 0.0));
    assert!(near(panes.left(), f32::from(sidebar.right())));
    assert!(near(panes.bottom(), f32::from(status.top())));
    assert!(near(status.size.height, 28.0));
}

/// The terminal is its own island under the panes: 2px 6px 6px margins
/// inside the main area's insets, rounded like the others.
#[gpui_kit::test]
fn the_terminal_is_an_island_in_floating_islands(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., FLOATING_ISLANDS_ID);
    set_zoom(cx, &fx, 100);
    run(cx, &fx, CommandId::ToggleTerminal);
    let island = get(cx, &fx, "terminal-island");
    let panes = get(cx, &fx, "pane-column");
    let win = window_size(cx, &fx);
    assert!(near(island.left(), 6.0), "terminal left inset {island:?}");
    assert!(
        near(win.width - island.right(), 6.0),
        "terminal right inset"
    );
    assert!(island.top() >= panes.bottom(), "under the panes");
    let (painted, scale) = quads(cx, &fx);
    let (r, bw, _) =
        island_box(&painted, scale, island).expect("the terminal island paints its box");
    assert!(
        (r - 14.0).abs() < 0.01 && (bw - 1.0).abs() < 0.01,
        "radius {r}, border {bw}"
    );
    // `.main-content` stacks above the terminal (`z-index: 1`), so the
    // islands above it cast their shadows over it: the pane island paints
    // after the terminal island.
    let index = |b: Bounds<Pixels>| {
        let device = |v: Pixels| (f32::from(v) * scale).round();
        painted.iter().position(|q| {
            q.bounds.origin.x.0.round() == device(b.origin.x)
                && q.bounds.origin.y.0.round() == device(b.origin.y)
                && q.bounds.size.width.0.round() == device(b.size.width)
                && q.bounds.size.height.0.round() == device(b.size.height)
        })
    };
    let (t, p) = (index(island), index(panes));
    assert!(
        t.zip(p).is_some_and(|(t, p)| t < p),
        "the pane paints over the terminal: {t:?} < {p:?}"
    );
}

/// Split panes: each pane its own island with the gap between them; the
/// focused one keeps full opacity.
#[gpui_kit::test]
fn split_panes_are_separate_islands(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., FLOATING_ISLANDS_ID);
    set_zoom(cx, &fx, 100);
    run(cx, &fx, CommandId::SplitRight);
    let a = get(cx, &fx, "pane-frame-1");
    let b = find(cx, &fx, "pane-frame-2").expect("the second pane's frame");
    let gap = f32::from(b.left() - a.right());
    assert!(gap >= 7.5, "the islands stand apart: {gap}px");
    let (painted, scale) = quads(cx, &fx);
    for (name, frame) in [("first", a), ("second", b)] {
        let (r, _, _) = island_box(&painted, scale, frame)
            .unwrap_or_else(|| panic!("the {name} pane paints its island"));
        assert!((r - 14.0).abs() < 0.01, "{name} radius {r}");
    }
}

/// PIX-1213 (g) (`PaneContainer.svelte` `--pane-divider-size`,
/// `pane-viewport.ts` `paneDividerSize`): the gutter between split panes is
/// 6px where they are boxes, but 8px in Floating Islands. Default's are flat
/// and meet at the divider's line (#2425).
#[gpui_kit::test]
fn split_panes_stand_a_pane_divider_apart_in_every_layout(cx: &mut TestAppContext) {
    for (layout, want) in [
        (DEFAULT_ID, 0.),
        (TERMINAL_ID, 6.),
        ("bevel", 6.),
        (FLOATING_ISLANDS_ID, 8.),
    ] {
        let fx = fixture(cx, 1200., layout);
        set_zoom(cx, &fx, 100);
        run(cx, &fx, CommandId::SplitRight);
        let a = get(cx, &fx, "pane-frame-1");
        let b = find(cx, &fx, "pane-frame-2").expect("the second pane's frame");
        let gap = f32::from(b.left() - a.right());
        assert!((gap - want).abs() <= 0.5, "{layout}: {gap}px, want {want}");
    }
}

/// `ExplorerPane.svelte`: in a split the inactive pane fades to 0.7, and the
/// pointer over it lifts it to 0.9 (`.explorer-pane.inactive:hover`, polish
/// #35). It has no edge to light in Default (#2425).
#[gpui_kit::test]
fn the_pointer_lifts_an_inactive_split_pane(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., DEFAULT_ID);
    set_zoom(cx, &fx, 100);
    run(cx, &fx, CommandId::ToggleDimUnfocusedPanes);
    run(cx, &fx, CommandId::SplitRight);
    let boxed = |cx: &mut TestAppContext| {
        let frame = get(cx, &fx, "pane-frame-1");
        let (painted, scale) = quads(cx, &fx);
        let device = |v: Pixels| (f32::from(v) * scale).round();
        let own = painted.iter().filter(|q| {
            q.bounds.origin.x.0.round() == device(frame.origin.x)
                && q.bounds.origin.y.0.round() == device(frame.origin.y)
                && q.bounds.size.width.0.round() == device(frame.size.width)
        });
        let (mut fill, mut edge) = (0f32, 0f32);
        for q in own {
            fill = fill.max(q.background.as_solid().unwrap_or_default().a);
            if q.border_widths.top.0 > 0. {
                edge = edge.max(q.border_color.a);
            }
        }
        (fill, edge)
    };
    let resting = boxed(cx);
    cx.update_window(fx.handle, |_, w, cx| w.hover("pane-frame-1", cx))
        .unwrap();
    settle(cx, &fx);
    let lifted = boxed(cx);
    assert!((resting.0 - 0.7).abs() < 0.01, "{resting:?}");
    assert!((lifted.0 - 0.9).abs() < 0.01, "{lifted:?}");
    assert_eq!((resting.1, lifted.1), (0., 0.), "no edge");
}

/// Switch Layout... previews as the selection moves, Escape restores the
/// saved layout and Enter saves the chosen one; the island toggle flips
/// between Floating Islands and Default, and compact folds into a flag.
#[gpui_kit::test]
fn switch_layout_previews_reverts_and_commits(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., DEFAULT_ID);
    set_zoom(cx, &fx, 100);
    let flush = get(cx, &fx, "sidebar-container");
    assert!(near(flush.left(), 0.0));

    run(cx, &fx, CommandId::SwitchLayout);
    let picker = cx
        .read(|cx| fx.ws.read(cx).theme_picker())
        .expect("the layout picker opens");
    let names = cx.read(|cx| picker.read(cx).names());
    assert!(
        names.iter().any(|n| n == "Floating Islands") && names.iter().any(|n| n == "Default"),
        "the built-in layouts are offered: {names:?}"
    );
    // Type to filter to Floating Islands: the window previews it.
    type_text(cx, &fx, "floating");
    let previewed = get(cx, &fx, "sidebar-container");
    assert!(
        near(previewed.left(), 6.0),
        "preview draws islands: {previewed:?}"
    );
    assert_eq!(layout_setting(cx), DEFAULT_ID, "a preview saves nothing");

    // Escape: the saved layout draws again.
    cx.update_window(fx.handle, |_, w, cx| {
        picker.update(cx, |p, cx| p.cancel(w, cx))
    })
    .unwrap();
    settle(cx, &fx);
    assert!(
        near(get(cx, &fx, "sidebar-container").left(), 0.0),
        "Escape reverts"
    );
    assert_eq!(layout_setting(cx), DEFAULT_ID);

    // Enter commits.
    run(cx, &fx, CommandId::SwitchLayout);
    let picker = cx.read(|cx| fx.ws.read(cx).theme_picker()).unwrap();
    assert_eq!(
        cx.read(|cx| picker.read(cx).selected_id()).as_deref(),
        Some(DEFAULT_ID),
        "the picker starts on the saved layout"
    );
    type_text(cx, &fx, "floating");
    cx.update_window(fx.handle, |_, w, cx| {
        picker.update(cx, |p, cx| p.commit(w, cx))
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(layout_setting(cx), FLOATING_ISLANDS_ID);
    assert!(near(get(cx, &fx, "sidebar-container").left(), 6.0));

    run(cx, &fx, CommandId::ToggleFloatingIslands);
    assert_eq!(layout_setting(cx), DEFAULT_ID);
    run(cx, &fx, CommandId::ToggleFloatingIslands);
    assert_eq!(layout_setting(cx), FLOATING_ISLANDS_ID);
    run(cx, &fx, CommandId::ToggleCompact);
    assert!(cx.read(|cx| AppState::get(cx).settings.compact));
}

/// A user layout dropped into the layouts folder is read by the reload the
/// config watcher triggers, and its own tokens draw: here a wider gap.
#[gpui_kit::test]
fn a_user_layout_applies_its_own_tokens(cx: &mut TestAppContext) {
    // A user layout's id is its file name, as the WebView's.
    let fx = fixture(cx, 1200., "wide-gaps.css");
    set_zoom(cx, &fx, 100);
    let flush = get(cx, &fx, "sidebar-container");
    assert!(
        near(flush.left(), 0.0),
        "an unknown layout draws as Default"
    );
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("wide-gaps.css"),
        "/*\n * @name Wide Gaps\n * @extends floating-islands\n */\n\
         :root[data-layout=\"wide-gaps.css\"] { --layout-gap: 20px; }\n",
    )
    .unwrap();
    let path = dir.path().to_path_buf();
    cx.update(|cx| {
        cx.global_mut::<AppState>().layouts_dir = Some(path);
        AppState::reload_user_layouts(cx);
    });
    settle(cx, &fx);
    let sidebar = get(cx, &fx, "sidebar-container");
    let panes = get(cx, &fx, "pane-column");
    assert!(
        near(panes.left() - sidebar.right(), 20.0),
        "the user's gap: {:?}",
        panes.left() - sidebar.right()
    );
    assert!(near(sidebar.left(), 6.0), "its base's insets: {sidebar:?}");
}

/// `e2e/translucency-opacity.spec.ts`: with no platform material (Windows
/// 10) neither Translucency row shows; on macOS/Windows both show when enabled,
/// changing opacity updates island alpha live, and toggling Translucency
/// leaves the live window alone, saying so on Windows only.
#[gpui_kit::test]
fn translucency_opacity_setting_and_toggle_follow_platform_material(cx: &mut TestAppContext) {
    use explorer_platform::translucency::Material;

    // No material: Settings hides both translucency rows.
    let linux = fixture(cx, 1200., FLOATING_ISLANDS_ID);
    cx.update(|cx| cx.global_mut::<AppState>().platform_material = None);
    run(cx, &linux, CommandId::OpenSettings);
    click(cx, &linux, "settings-nav-appearance");
    assert!(find(cx, &linux, "setting-translucency").is_none());
    assert!(find(cx, &linux, "setting-translucency-opacity").is_none());

    // macOS vibrancy with translucency on: build a fresh window with material.
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let start = explorer_gpui::domain::wire::to_wire(&root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.settings.new_tab_home = false;
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.platform_material = Some(Material::Vibrancy);
        state.settings.layout_theme = FLOATING_ISLANDS_ID.into();
        state.settings.theme = "dark".into();
        state.settings.translucency = true;
        state.settings.translucency_opacity = 55;
        state.settings.show_window_controls = false;
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1200.), px(720.)),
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
        handle,
        ws,
    };
    settle(cx, &fx);
    // Over the material no overlay colour matches what shows through, so
    // a tab title has no fade overlay (it painted a pale block before).
    run(cx, &fx, CommandId::NewTab);
    settle(cx, &fx);
    assert!(
        find(cx, &fx, ("tab-title", 0usize)).is_some(),
        "the strip shows"
    );
    assert!(
        find(cx, &fx, ("tab-fade", 0usize)).is_none()
            && find(cx, &fx, ("tab-fade", 1usize)).is_none(),
        "no title fade over a window material"
    );
    run(cx, &fx, CommandId::CloseTab);
    settle(cx, &fx);

    let island_alpha = |cx: &mut TestAppContext| {
        cx.update_window(fx.handle, |_, w, cx| {
            let lt = ui::layout::tokens(w, cx);
            let a_body = lt.app.color.3 as f64 / 255.0;
            let a_panel = lt.panes.fill.3 as f64 / 255.0;
            1.0 - (1.0 - a_body) * (1.0 - a_panel)
        })
        .unwrap()
    };
    let a55 = island_alpha(cx);
    assert!((a55 - 0.545).abs() <= 0.02, "default 55%: {a55:.3}");

    // Settings shows both Translucency and Translucency Opacity.
    run(cx, &fx, CommandId::OpenSettings);
    click(cx, &fx, "settings-nav-appearance");
    assert!(find(cx, &fx, "setting-translucency").is_some());
    assert!(find(cx, &fx, "setting-translucency-opacity").is_some());
    // A 20-100 slider with its value in the description
    // (`TranslucencyOpacitySetting.svelte`).
    assert!(
        find(cx, &fx, "setting-slider-translucency-opacity").is_some(),
        "a slider, not a stepper"
    );
    assert!(find(cx, &fx, "setting-inc-translucency-opacity").is_none());
    let texts: Vec<String> = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .map(|t| t.text().to_string())
                .collect()
        })
        .unwrap();
    assert!(texts.iter().any(|t| {
        t
        == "How much of the frosted-glass material the panels hide (55%, lower = more see-through)"
    }));
    cx.simulate_keystrokes(fx.handle, "escape");
    settle(cx, &fx);

    // Changing opacity updates live.
    cx.update(|cx| AppState::update_settings(cx, |s| s.translucency_opacity = 20));
    settle(cx, &fx);
    let a20 = island_alpha(cx);
    assert!((a20 - 0.20).abs() <= 0.02, "20%: {a20:.3}");

    cx.update(|cx| AppState::update_settings(cx, |s| s.translucency_opacity = 100));
    settle(cx, &fx);
    let a100 = island_alpha(cx);
    assert!(a100 >= 0.99, "100% solid: {a100:.3}");

    // Toggling Translucency from the command palette explains that it applies
    // to new windows, hides the opacity row in Settings, and keeps the live
    // window's built material unchanged.
    run(cx, &fx, CommandId::ToggleTranslucency);
    assert!(!cx.read(|cx| AppState::get(cx).settings.translucency));
    assert_eq!(
        cx.update_window(fx.handle, |_, w, cx| ui::layout::window_material(w, cx))
            .unwrap(),
        Some(Material::Vibrancy),
        "live window keeps its built material"
    );
    let toasts: Vec<String> = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .map(|t| t.text().to_string())
                .collect()
        })
        .unwrap();
    // `toggleTranslucency` explains it on Windows only.
    assert!(
        !toasts
            .iter()
            .any(|t| t.contains("Translucency changes apply to new windows.")),
        "no toast for macOS vibrancy: {toasts:?}"
    );
    // On Windows (Acrylic/Mica, #1923), toggling Translucency updates the live
    // window's material without a restart toast.
    cx.update(|cx| cx.global_mut::<AppState>().platform_material = Some(Material::Acrylic));
    run(cx, &fx, CommandId::ToggleTranslucency);
    settle(cx, &fx);
    assert!(cx.read(|cx| AppState::get(cx).settings.translucency));
    assert_eq!(
        cx.update_window(fx.handle, |_, w, cx| ui::layout::window_material(w, cx))
            .unwrap(),
        Some(Material::Acrylic),
        "Windows window adopts translucency live"
    );
    let toasts: Vec<String> = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .map(|t| t.text().to_string())
                .collect()
        })
        .unwrap();
    assert!(
        !toasts
            .iter()
            .any(|t| t.contains("Translucency changes apply to new windows.")),
        "no restart toast on Windows (#1923): {toasts:?}"
    );
    run(cx, &fx, CommandId::ToggleTranslucency);
    settle(cx, &fx);
    assert_eq!(
        cx.update_window(fx.handle, |_, w, cx| ui::layout::window_material(w, cx))
            .unwrap(),
        None,
        "Windows window returns to opaque live"
    );
    run(cx, &fx, CommandId::OpenSettings);
    click(cx, &fx, "settings-nav-appearance");
    assert!(find(cx, &fx, "setting-translucency").is_some());
    assert!(
        find(cx, &fx, "setting-translucency-opacity").is_none(),
        "opacity row hidden when translucency is off"
    );
}

fn entry(fx: &Fixture, name: &str) -> String {
    let root = explorer_gpui::domain::wire::canonicalize(fx._dir.path()).unwrap();
    format!(
        "entry-{}",
        // By component: Windows' paths have no `/`.
        explorer_gpui::domain::wire::to_wire(
            &root.join(name.split('/').collect::<std::path::PathBuf>())
        )
    )
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    settle(cx, fx);
}

/// The topmost painted fill exactly at `b` (window pixels).
fn fill_of(quads: &[Quad], scale: f32, b: Bounds<Pixels>) -> Option<Quad> {
    let device = |v: Pixels| (f32::from(v) * scale).round();
    quads
        .iter()
        .rev()
        .find(|q| {
            q.bounds.origin.x.0.round() == device(b.origin.x)
                && q.bounds.origin.y.0.round() == device(b.origin.y)
                && q.bounds.size.width.0.round() == device(b.size.width)
                && q.bounds.size.height.0.round() == device(b.size.height)
                && !q.background.is_transparent()
        })
        .cloned()
}

fn solid(q: &Quad) -> gpui_kit::Hsla {
    match common::paint::paint_at(
        q,
        1.0,
        Point::new(
            q.bounds.origin.x.0 + q.bounds.size.width.0 / 2.,
            q.bounds.origin.y.0 + q.bounds.size.height.0 / 2.,
        ),
    ) {
        Some(common::paint::Paint::Solid(c)) => c,
        other => panic!("not a solid fill: {other:?}"),
    }
}

fn height(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> f32 {
    let id = id.into();
    let name = format!("{id:?}");
    f32::from(
        find(cx, fx, id)
            .unwrap_or_else(|| panic!("{name} drawn"))
            .size
            .height,
    )
}

/// `compact-density.css` (#1878): Compact shrinks every chrome height of
/// the applied layout (30px title bar, 26px tabs, 32px toolbar with 24px
/// buttons and a 24px address field, 22px sidebar entries, column header
/// and Details rows, 20px status bar), and only those.
#[gpui_kit::test]
fn compact_density_draws_every_chrome_height(cx: &mut TestAppContext) {
    for (compact, want) in [
        (false, [38., 30., 40., 28., 30., 34., 32., 28.]),
        (true, [30., 26., 32., 24., 24., 22., 22., 20.]),
    ] {
        let fx = fixture_with(cx, 1200., DEFAULT_ID, move |s| {
            s.compact = compact;
            s.show_window_controls = true;
            s.zoom_level = 100.;
        });
        let row = entry(&fx, "notes.md");
        let got = [
            height(cx, &fx, "title-bar"),
            height(cx, &fx, ("tab", 0usize)),
            height(cx, &fx, "nav-bar"),
            height(cx, &fx, "back"),
            height(cx, &fx, "breadcrumbs"),
            height(cx, &fx, "side-Bookmarks-0"),
            height(cx, &fx, SharedString::from(row)),
            height(cx, &fx, "status-bar"),
        ];
        for (i, (g, w)) in got.iter().zip(want).enumerate() {
            assert!(
                (g - w).abs() <= 0.5,
                "compact {compact}: height {i} is {g}, want {w} ({got:?})"
            );
        }
    }
}

/// PIX-4(g): a sorting column's header is a `<button>` on the UA's
/// `line-height: normal` (11px Inter: a 14px line); Type, which does not
/// sort, is a `<div>` on the body's 1.5 line that keeps `.column-header`'s 4px
/// padding, which Compact's `[data-region="column-header"] button` rule does
/// not reach. Headless WebKit (static page of `DetailsView.svelte`'s header
/// and `compact-density.css`): 37.5 / 35 regular with / without a `<div>`
/// column, 25.5 / 22 compact (35.27 device px at 140%, the capture's 35).
#[gpui_kit::test]
fn the_column_header_is_as_tall_as_webkit_lays_its_buttons_and_divs(cx: &mut TestAppContext) {
    for (compact, divs, want) in [
        (false, true, 37.5),
        (false, false, 35.),
        (true, true, 25.5),
        (true, false, 22.),
    ] {
        let fx = fixture_with(cx, 1200., DEFAULT_ID, move |s| {
            s.compact = compact;
            s.zoom_level = 100.;
            s.column_visibility.kind = divs;
        });
        let header = height(cx, &fx, "details-header");
        assert!(
            (header - want).abs() <= 0.25,
            "compact {compact}, div column {divs}: header {header}, want {want}"
        );
    }
}

/// The first drawn text reading `text`, inside the element `within`.
fn text_in(
    cx: &mut TestAppContext,
    fx: &Fixture,
    within: &'static str,
    text: &str,
) -> Option<gpui_kit::base::test_support::TextSnapshot> {
    let id = ElementId::from(within);
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|t| t.path().contains(&id) && t.text() == text)
    })
    .unwrap()
}

/// The 1px lines painted in `colour`, as (left, top, right, bottom) in
/// window pixels.
fn lines_in(cx: &mut TestAppContext, fx: &Fixture, colour: gpui_kit::Hsla) -> Vec<[f32; 4]> {
    let (painted, scale) = quads(cx, fx);
    painted
        .iter()
        .filter(|q| {
            q.background
                .as_solid()
                .is_some_and(|c| common::paint::same(c, colour))
        })
        .map(|q| {
            let b = q.bounds;
            let (x, y) = (b.origin.x.0 / scale, b.origin.y.0 / scale);
            let (w, h) = (b.size.width.0 / scale, b.size.height.0 / scale);
            [x, y, x + w, y + h]
        })
        .filter(|[x, y, r, b]| (r - x - 1.).abs() < 0.6 || (b - y - 1.).abs() < 0.6)
        .collect()
}

/// `terminal.css` (#2362): the panels are framed and line up, each frame
/// broken round its title, and the focused pane's is in the accent with the
/// cursor's place in its bottom edge.
#[gpui_kit::test]
fn terminal_frames_line_up_and_break_round_their_titles(cx: &mut TestAppContext) {
    for zoom in [100u32, 125] {
        let fx = fixture_with(cx, 1200., TERMINAL_ID, |s| {
            s.theme = "dark".into();
        });
        set_zoom(cx, &fx, zoom);
        click(cx, &fx, SharedString::from(entry(&fx, "notes.md")));
        let t = cx
            .update_window(fx.handle, |_, w, cx| ui::layout::tokens(w, cx))
            .unwrap();
        let frame = t.frame.expect("Terminal frames its panels");
        let folder = {
            let root = explorer_gpui::domain::wire::canonicalize(fx._dir.path()).unwrap();
            common::wire(&root)
                .rsplit(['/', '\\'])
                .next()
                .unwrap()
                .to_string()
        };
        let texts = cx
            .update_window(fx.handle, |_, w, _| gpui_kit::base::test_support::texts(w))
            .unwrap();
        let title = |text: &str| {
            texts
                .iter()
                .find(|t| t.text() == text)
                .unwrap_or_else(|| panic!("{text} in a frame"))
                .bounds()
        };
        let (places, path) = (title("Places"), title("Path"));
        assert!(
            near(places.center().y, f32::from(path.center().y)),
            "the top frames line up: {places:?} {path:?}"
        );
        let rest = lines_in(cx, &fx, ui::theme::hsla(frame.line));
        let lit = lines_in(cx, &fx, ui::theme::hsla(frame.active));
        // No line runs through a title.
        for (at, lines) in [
            (places, &rest),
            (path, &rest),
            (title(&folder), &lit),
            (title("3 of 4"), &lit),
        ] {
            let (x, y) = (f32::from(at.center().x), f32::from(at.center().y));
            let level: Vec<_> = lines
                .iter()
                .filter(|[_, t, _, b]| (t - y).abs() < 2. && b - t < 2.)
                .collect();
            assert!(level.len() >= 2, "{at:?}: a line on each side of the title");
            assert!(
                level.iter().all(|[l, _, r, _]| x < *l || x > *r),
                "{at:?}: a line crosses the title: {level:?}"
            );
        }
        // The sidebar's frame and the focused pane's end on one line.
        let bottom = |lines: &[[f32; 4]]| lines.iter().fold(0f32, |m, l| m.max(l[3]));
        assert!(
            (bottom(&rest) - bottom(&lit)).abs() < 0.6,
            "at {zoom}%: {} and {}",
            bottom(&rest),
            bottom(&lit)
        );
    }
}

/// The accent marks what is selected: a solid bar under an entry in every
/// view, and under the current folder's bookmark, with text that reads on it.
#[gpui_kit::test]
fn terminal_marks_the_selection_and_the_current_folder(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, 1200., TERMINAL_ID, |s| {
        s.zoom_level = 100.;
        s.theme = "light".into();
    });
    let theme = cx.read(|cx| ui::theme::Tokens::get(cx).t);
    let accent = ui::theme::hsla(theme.accent);
    let row = entry(&fx, "notes.md");
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        run(cx, &fx, view);
        click(cx, &fx, SharedString::from(row.clone()));
        let (painted, scale) = quads(cx, &fx);
        let bar = fill_of(&painted, scale, get_id(cx, &fx, &row)).expect("the entry's fill");
        assert!(
            common::paint::same(solid(&bar), accent),
            "{view:?}: {bar:?}"
        );
        assert_eq!(bar.corner_radii.top_left.0, 0.0, "{view:?}: a square bar");
    }
    let bookmark = |cx: &mut TestAppContext, i: usize| {
        let b = find(cx, &fx, SharedString::from(format!("side-Bookmarks-{i}")))
            .unwrap_or_else(|| panic!("bookmark {i}"));
        let (painted, scale) = quads(cx, &fx);
        fill_of(&painted, scale, b).is_some_and(|q| common::paint::same(solid(&q), accent))
    };
    let marked = |cx: &mut TestAppContext| (0..4).filter(|i| bookmark(cx, *i)).count();
    assert_eq!(marked(cx), 0, "home is no bookmark");
    let docs = common::wire(
        &explorer_gpui::domain::wire::canonicalize(fx._dir.path())
            .unwrap()
            .join("Documents"),
    );
    cx.update(|cx| fx.ws.update(cx, |ws, cx| ws.navigate_active(&docs, cx)));
    settle(cx, &fx);
    assert_eq!(marked(cx), 1, "Documents is where the pane is");
}

/// The status bar names keys as they are bound, and a hint that does not
/// fit a narrow window is dropped whole.
#[gpui_kit::test]
fn terminal_key_hints_follow_the_bindings_and_never_clip(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., TERMINAL_ID);
    set_zoom(cx, &fx, 100);
    for what in ["open", "commands", "rename", "preview"] {
        assert!(text_in(cx, &fx, "status-hints", what).is_some(), "{what}");
    }
    assert!(text_in(cx, &fx, "status-hints", "F2").is_some());
    for width in [1200., 700., 420.] {
        let fx = fixture(cx, width, TERMINAL_ID);
        set_zoom(cx, &fx, 100);
        let hints = get(cx, &fx, "status-hints");
        for what in ["open", "commands", "rename", "preview"] {
            let Some(t) = text_in(cx, &fx, "status-hints", what) else {
                continue;
            };
            let b = t.bounds();
            let shown = b.top() < hints.bottom();
            assert!(
                !shown || b.right() <= hints.right() + px(0.5),
                "{width}: {what} is cut at {hints:?}: {b:?}"
            );
        }
    }
}

/// The count set in the frame's bottom edge hangs half inside it: a list
/// scrolled to its end stops clear of the digits, which are the selection
/// bar's own colour.
#[gpui_kit::test]
fn terminal_keeps_the_last_row_clear_of_the_count(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., TERMINAL_ID);
    set_zoom(cx, &fx, 100);
    let root = explorer_gpui::domain::wire::canonicalize(fx._dir.path()).unwrap();
    let deep = root.join("Documents");
    for i in 0..60 {
        fs::write(deep.join(format!("f{i:02}.txt")), "x").unwrap();
    }
    let deep = common::wire(&deep);
    cx.update(|cx| fx.ws.update(cx, |ws, cx| ws.navigate_active(&deep, cx)));
    settle(cx, &fx);
    for view in [CommandId::ViewDetails, CommandId::ViewList] {
        run(cx, &fx, view);
        cx.simulate_keystrokes(fx.handle, "ctrl-end");
        settle(cx, &fx);
        let last = get_id(cx, &fx, &entry(&fx, "Documents/f59.txt"));
        let count = cx
            .update_window(fx.handle, |_, w, _| {
                gpui_kit::base::test_support::texts(w)
                    .into_iter()
                    .find(|t| t.text() == "60 of 60")
            })
            .unwrap()
            .expect("the count of the last file");
        // 12px digits reach 4.5px above the line they are centred on.
        let digits = f32::from(count.bounds().center().y) - 4.5;
        assert!(
            f32::from(last.bottom()) <= digits,
            "{view:?}: {last:?} runs into {:?}",
            count.bounds()
        );
    }
}

/// Miller's columns are part of the pane: their open folder is the layout's
/// solid bar and their icons the layout's.
#[gpui_kit::test]
fn terminal_draws_miller_columns_in_its_own_look(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, 1200., TERMINAL_ID, |s| s.zoom_level = 100.);
    let root = explorer_gpui::domain::wire::canonicalize(fx._dir.path()).unwrap();
    let docs = common::wire(&root.join("Documents"));
    cx.update(|cx| fx.ws.update(cx, |ws, cx| ws.navigate_active(&docs, cx)));
    run(cx, &fx, CommandId::ToggleMillerColumns);
    let accent = cx.read(|cx| ui::theme::hsla(ui::theme::Tokens::get(cx).t.accent));
    let open = get_id(cx, &fx, &format!("miller-entry-{docs}"));
    let (painted, scale) = quads(cx, &fx);
    let bar = fill_of(&painted, scale, open).expect("the open folder's fill");
    assert!(common::paint::same(solid(&bar), accent), "{bar:?}");
    assert_eq!(bar.corner_radii.top_left.0, 0.0);
}

/// Icon Theme's "follow the colour theme" is Terminal's outlines in every
/// place that resolves it, and still the colour theme's elsewhere; a pack
/// chosen by hand stays.
#[gpui_kit::test]
fn terminal_suggests_its_icons_only_while_the_choice_follows(cx: &mut TestAppContext) {
    use explorer_gpui::domain::file_icons::IconPack;
    use explorer_gpui::ui::theme::Tokens;
    let mut drawn = |layout: &str, choice: &'static str| {
        let fx = fixture_with(cx, 1200., layout, move |s| s.icon_theme = choice.into());
        cx.update_window(fx.handle, |_, w, cx| {
            let pack = Tokens::in_window(w, cx).icon_pack;
            assert_eq!(
                pack,
                Tokens::chosen_pack(choice, w, cx),
                "the picker agrees"
            );
            pack
        })
        .unwrap()
    };
    assert_eq!(drawn(TERMINAL_ID, "default"), IconPack::Minimal);
    assert_eq!(drawn(TERMINAL_ID, "material"), IconPack::Material);
    assert_ne!(drawn(DEFAULT_ID, "default"), IconPack::Minimal);
}

/// Without the path bar nothing else names the whole path, so the status bar
/// keeps it and drops the hints.
#[gpui_kit::test]
fn terminal_keeps_the_path_in_the_status_bar_without_a_path_bar(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, 1200., TERMINAL_ID, |s| s.show_address_bar = false);
    assert!(find(cx, &fx, "status-hints").is_none());
    assert!(find(cx, &fx, "status-path").is_some());
}

/// Over a Background Image a Terminal title ends in an ellipsis, as the bare
/// body has no one colour to fade into; Default keeps its fade.
#[gpui_kit::test]
fn only_terminal_drops_the_title_fade_over_a_wallpaper(cx: &mut TestAppContext) {
    for (layout, fades) in [(TERMINAL_ID, false), (DEFAULT_ID, true)] {
        let fx = fixture_with(cx, 1200., layout, |s| {
            s.show_window_controls = true;
            s.background_image = "/nowhere/wall.png".into();
        });
        assert_eq!(
            find(cx, &fx, ("tab-fade", 0usize)).is_some(),
            fades,
            "{layout}"
        );
    }
}

/// Default's and Terminal's tabs pad 12px before their icon, and the active
/// title is semibold.
#[gpui_kit::test]
fn tabs_pad_their_icon_and_embolden_the_active_title(cx: &mut TestAppContext) {
    for (layout, inactive_pad, weight) in [
        (TERMINAL_ID, 12., gpui_kit::FontWeight::SEMIBOLD),
        (DEFAULT_ID, 12., gpui_kit::FontWeight::SEMIBOLD),
    ] {
        let fx = fixture_with(cx, 1200., layout, |s| {
            s.show_window_controls = true;
            s.zoom_level = 140.;
        });
        run(cx, &fx, CommandId::NewTab);
        let texts = cx
            .update_window(fx.handle, |_, w, _| gpui_kit::base::test_support::texts(w))
            .unwrap();
        for (i, pad) in [(0usize, inactive_pad), (1, 12.)] {
            let tab = get_tab(cx, &fx, i);
            let id = ElementId::from(("tab", i));
            let title = texts
                .iter()
                .find(|t| t.path().contains(&id) && !t.text().is_empty())
                .unwrap_or_else(|| panic!("{layout}: tab {i}'s title"));
            // The padding, the 16px icon and the 8px gap.
            let start = f32::from(title.bounds().left() - tab.left()) / 1.4;
            assert!(
                (start - (pad + 24.)).abs() <= 1.,
                "{layout}: tab {i}'s title starts {start} in, want {}",
                pad + 24.
            );
            if i == 1 {
                assert_eq!(title.font_weight(), weight, "{layout}: the active title");
            }
        }
    }
}

fn get_id(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Bounds<Pixels> {
    find(cx, fx, SharedString::from(id.to_string())).unwrap_or_else(|| panic!("{id} drawn"))
}

/// An inactive tab's title fade: its bounds and the gradient quad it paints
/// (the topmost gradient with its left edge and width), by its index in
/// paint order.
fn title_fade(
    cx: &mut TestAppContext,
    fx: &Fixture,
    i: usize,
) -> (Bounds<Pixels>, Vec<Quad>, usize, f32) {
    let b = find(cx, fx, ("tab-fade", i)).unwrap_or_else(|| panic!("tab {i}'s fade"));
    let (painted, scale) = quads(cx, fx);
    let device = |v: Pixels| (f32::from(v) * scale).round();
    let fade = painted
        .iter()
        .rposition(|q| {
            q.bounds.origin.x.0.round() == device(b.origin.x)
                && q.bounds.size.width.0.round() == device(b.size.width)
                && q.background.as_solid().is_none()
                && !q.background.is_transparent()
        })
        .expect("the fade paints a gradient");
    (b, painted, fade, scale)
}

/// `.tab-title` fades out as a mask on its text (`window-tab-bar.css`), so
/// where the title has no ink an inactive tab shows exactly what lies under
/// it. The shell ramps into a colour instead, so that colour must be the
/// one painted beneath: the strip's, or under a hovered tab its pill's. At
/// rest and hovered, regular and compact.
#[gpui_kit::test]
fn an_inactive_tab_title_fades_into_what_is_painted_beneath_it(cx: &mut TestAppContext) {
    use gpui_kit::point;
    for (layout, compact) in [(DEFAULT_ID, false), (DEFAULT_ID, true)] {
        let fx = fixture_with(cx, 1200., layout, move |s| {
            s.show_window_controls = true;
            s.zoom_level = 100.;
            s.theme = "dark".into();
            s.compact = compact;
        });
        run(cx, &fx, CommandId::NewTab);
        run(cx, &fx, CommandId::NewTab);
        for hovered in [false, true] {
            let ctx = format!("{layout}, compact {compact}, hovered {hovered}");
            if hovered {
                cx.update_window(fx.handle, |_, w, cx| w.hover(("tab", 0usize), cx))
                    .unwrap();
                settle(cx, &fx);
            }
            let (b, painted, fade, scale) = title_fade(cx, &fx, 0);
            let mut beneath = painted.clone();
            beneath.remove(fade);
            let y = f32::from(b.center().y);
            // Default draws its rest strip in the seam raster (not a quad), so
            // compare the fade's end against the composited strip colour there;
            // under a hover pill, compare against the quads beneath.
            if !hovered {
                let lt = outline_tokens(cx, &fx);
                let body = ui::layout::body_at(&lt, 600., 19., 1200., 720.);
                let under = lt.tab.titlebar.map_or(body, |t| t.over(body));
                let strip = lt.tab.shade.over(under);
                let want = [
                    strip.0 as f32 / 255.,
                    strip.1 as f32 / 255.,
                    strip.2 as f32 / 255.,
                ];
                let end = point(f32::from(b.right()) - 0.5, y);
                let seen = seen_at(&painted, scale, end);
                assert!(
                    seen.iter().zip(&want).all(|(a, b)| (a - b).abs() < 0.008),
                    "{ctx}: fade end shows {seen:?}, strip raster is {want:?}"
                );
            } else {
                for k in [0.25, 0.5, 0.75, 0.97] {
                    let p = point(f32::from(b.left()) + f32::from(b.size.width) * k, y);
                    let (seen, under) = (seen_at(&painted, scale, p), seen_at(&beneath, scale, p));
                    assert!(
                        seen.iter().zip(&under).all(|(a, b)| (a - b).abs() < 0.006),
                        "{ctx}: {k} into the fade shows {seen:?}, beneath it is {under:?}"
                    );
                }
            }
        }
    }
}

/// A hovered Terminal tab paints no pill and no wash, so its title fades
/// into the same body as at rest, not into a pill's colour.
#[gpui_kit::test]
fn a_hovered_terminal_tab_fades_into_the_strip_it_shows_at_rest(cx: &mut TestAppContext) {
    use gpui_kit::point;
    let fx = fixture_with(cx, 1200., TERMINAL_ID, |s| {
        s.show_window_controls = true;
        s.zoom_level = 100.;
    });
    run(cx, &fx, CommandId::NewTab);
    run(cx, &fx, CommandId::NewTab);
    let end_colour = |cx: &mut TestAppContext| {
        let (b, painted, fade, scale) = title_fade(cx, &fx, 0);
        let p = point(f32::from(b.right()) - 0.05, f32::from(b.center().y));
        common::paint::colour_at(&painted[fade], scale, p)
            .expect("the fade's end")
            .to_rgb()
    };
    let rest = end_colour(cx);
    cx.update_window(fx.handle, |_, w, cx| w.hover(("tab", 0usize), cx))
        .unwrap();
    settle(cx, &fx);
    let hover = end_colour(cx);
    assert!(
        [(rest.r, hover.r), (rest.g, hover.g), (rest.b, hover.b)]
            .iter()
            .all(|(a, b)| (a - b).abs() < 0.006),
        "hovered, the fade ends in {hover:?}, at rest in {rest:?}"
    );
}

/// Default's tabs stand 1px apart: headless WebKit lays three 220px tabs out
/// at 0, 221 and 442, and New tab at 667 (tab boxes from the first tab's left
/// edge; `tabfade-notes.md`).
#[gpui_kit::test]
fn tabs_stand_where_webkit_lays_them_out(cx: &mut TestAppContext) {
    {
        let (layout, want) = (DEFAULT_ID, [221., 442., 667.]);
        for zoom in [100u32, 140] {
            let fx = fixture_with(cx, 1600., layout, |s| s.show_window_controls = true);
            run(cx, &fx, CommandId::NewTab);
            run(cx, &fx, CommandId::NewTab);
            set_zoom(cx, &fx, zoom);
            let z = zoom as f32 / 100.;
            let tabs: Vec<_> = (0..3).map(|i| get_tab(cx, &fx, i)).collect();
            let new_tab = get(cx, &fx, "new-tab");
            let got = [tabs[1].left(), tabs[2].left(), new_tab.left()].map(|x| x - tabs[0].left());
            for (g, w) in got.iter().zip(want) {
                assert!(
                    near(*g, w * z),
                    "{layout} at {zoom}%: {got:?}, want {want:?} x {z}"
                );
            }
            for t in &tabs {
                assert!(near(t.size.width, 220. * z), "{layout} at {zoom}%: {t:?}");
            }
        }
    }
}

/// Premium Theme Effects: the crumbs are 12px accent-tinted pills, 3px
/// apart (`light.css`); without it they are transparent.
#[gpui_kit::test]
fn premium_breadcrumbs_draw_as_accent_pills(cx: &mut TestAppContext) {
    for premium in [true, false] {
        let fx = fixture_with(cx, 1200., DEFAULT_ID, move |s| {
            s.zoom_level = 100.;
            s.theme = "light".into();
            s.premium_theme = premium;
        });
        let (painted, scale) = quads(cx, &fx);
        let anchor = get(cx, &fx, "crumb-anchor");
        let pill = fill_of(&painted, scale, anchor);
        let centre = Point::new(
            f32::from(anchor.origin.x + anchor.size.width / 2.),
            f32::from(anchor.origin.y + anchor.size.height / 2.),
        );
        if premium {
            let pill = pill.expect("the anchor crumb paints its pill");
            // 12px, clamped to half the crumb's height as CSS does.
            let want = 12.0f32.min(f32::from(anchor.size.height) / 2.0);
            let got = pill.corner_radii.top_left.0 / scale;
            assert!((got - want).abs() < 0.01, "radius {got}, want {want}");
            // A rounded clip splits the quad into masked pieces: read the
            // colour on top at the crumb's centre.
            let c = match common::paint::top_paint(&painted, scale, centre) {
                Some(common::paint::Paint::Solid(c)) => c.to_rgb(),
                other => panic!("the pill's fill: {other:?}"),
            };
            assert!((c.a - 0.05).abs() < 0.01 && c.b > 0.7, "{c:?}");
        } else {
            assert!(pill.is_none(), "flat crumbs paint nothing: {pill:?}");
        }
    }
}

fn frame_bars(
    cx: &mut TestAppContext,
    fx: &Fixture,
    frame: &str,
    id: &'static str,
) -> Vec<Bounds<Pixels>> {
    let frame = SharedString::from(frame.to_string());
    cx.update_window(fx.handle, |_, w, _| {
        w.within(frame)
            .find_all(id)
            .iter()
            .map(|e| e.bounds())
            .collect()
    })
    .unwrap()
}

/// `ExplorerPane.svelte` holds its own `NavigationBar`: in a split, each
/// pane's bar sits inside its own island, shows its own folder, and a
/// press on another pane's bar makes that pane the active one.
#[gpui_kit::test]
fn split_panes_each_have_their_own_navigation_bar(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., FLOATING_ISLANDS_ID);
    set_zoom(cx, &fx, 100);
    run(cx, &fx, CommandId::SplitRight);
    let all = cx
        .update_window(fx.handle, |_, w, _| w.find_all("nav-bar").len())
        .unwrap();
    assert_eq!(all, 2, "one bar per pane");
    for frame in ["pane-frame-1", "pane-frame-2"] {
        let island = get_id(cx, &fx, frame);
        let bars = frame_bars(cx, &fx, frame, "nav-bar");
        assert_eq!(bars.len(), 1, "{frame} has its own bar");
        let bar = bars[0];
        assert!(
            bar.left() >= island.left()
                && bar.right() <= island.right()
                && near(bar.top(), f32::from(island.top()) + 1.0),
            "{frame}'s bar heads its island: {bar:?} in {island:?}"
        );
    }
    // Pane 2 (the active one) goes into Documents: only its bar follows.
    let root = explorer_gpui::domain::wire::canonicalize(fx._dir.path()).unwrap();
    let docs = explorer_gpui::domain::wire::to_wire(&root.join("Documents"));
    cx.update(|cx| {
        let pane = fx.ws.read(cx).active_pane();
        pane.update(cx, |p, cx| p.navigate(&docs, cx));
    });
    settle(cx, &fx);
    let crumbs = |cx: &mut TestAppContext, frame: &str| {
        let frame = SharedString::from(frame.to_string());
        cx.update_window(fx.handle, |_, w, _| {
            (0..64)
                .filter(|i| {
                    w.within(frame.clone())
                        .try_find(SharedString::from(format!("crumb-{i}")))
                        .is_some()
                })
                .count()
        })
        .unwrap()
    };
    let (one, two) = (crumbs(cx, "pane-frame-1"), crumbs(cx, "pane-frame-2"));
    assert_eq!(two, one + 1, "pane 2's bar shows Documents, pane 1's not");
    // A press on pane 1's bar activates pane 1.
    cx.update_window(fx.handle, |_, w, cx| {
        w.within(SharedString::from("pane-frame-1"))
            .click("crumb-anchor", cx)
    })
    .unwrap();
    settle(cx, &fx);
    let active = cx.read(|cx| fx.ws.read(cx).workspace().active_pane());
    assert_eq!(active, 1, "the pressed bar's pane is active");
    // A button on the other pane's bar hands that pane the keyboard too:
    // list keys go to the pane the toolbar now acts on.
    cx.update_window(fx.handle, |_, w, cx| {
        w.within(SharedString::from("pane-frame-2")).click("up", cx)
    })
    .unwrap();
    settle(cx, &fx);
    let (active, focused) = cx
        .update_window(fx.handle, |_, w, cx| {
            let ws = fx.ws.read(cx);
            let id = ws.workspace().active_pane();
            let pane = ws.pane(id).expect("the active pane").read(cx);
            (id, pane.focus_handle_ref().is_focused(w))
        })
        .unwrap();
    assert_eq!(active, 2, "the pressed button's pane is active");
    assert!(focused, "and holds the keyboard");
    // So does a press on the bar's empty space (its left padding).
    use gpui_kit::test::ClickOptions;
    let bar = frame_bars(cx, &fx, "pane-frame-1", "nav-bar")[0];
    cx.update_window(fx.handle, |_, w, cx| {
        w.click_with_options(
            "pane-frame-1",
            ClickOptions::new()
                .with_offset(gpui_kit::point(px(3.), px(f32::from(bar.size.height) / 2.))),
            cx,
        )
    })
    .ok();
    settle(cx, &fx);
    let active = cx.read(|cx| fx.ws.read(cx).workspace().active_pane());
    assert_eq!(active, 1, "a press on the bar's empty space");
}

/// Floating Islands hoists a lone pane's Miller
/// columns into their own island on the left (`millerHoistedToIsland`,
/// #434); a split keeps them inline in each pane (#1699), and so does a
/// flat layout.
#[gpui_kit::test]
fn floating_islands_hoists_a_lone_panes_miller_columns(cx: &mut TestAppContext) {
    // Beside the sidebar as well (#2634), and inline in a split.
    let fx = fixture_with(cx, 1200., FLOATING_ISLANDS_ID, |s| s.miller_layers = 1);
    let island = find(cx, &fx, "miller-island").expect("the Miller island");
    let sidebar = get(cx, &fx, "sidebar-container");
    assert!(near(island.left() - sidebar.right(), 8.0), "{island:?}");
    run(cx, &fx, CommandId::SplitRight);
    assert!(find(cx, &fx, "miller-island").is_none());
    let fx = fixture_with(cx, 1200., FLOATING_ISLANDS_ID, |s| {
        s.show_sidebar = false;
        s.miller_layers = 1;
        s.zoom_level = 100.;
    });
    let island = find(cx, &fx, "miller-island").expect("the Miller island");
    let panes = get(cx, &fx, "pane-column");
    assert!(
        near(island.left(), 6.0),
        "where the sidebar stood: {island:?}"
    );
    assert!(
        near(panes.left() - island.right(), 8.0),
        "the gap: {island:?} {panes:?}"
    );
    let columns = get(cx, &fx, "miller-1");
    assert!(
        columns.left() >= island.left() && columns.right() <= island.right(),
        "the columns are inside the island"
    );
    let (painted, scale) = quads(cx, &fx);
    // `floating-islands.css`: rounded and shadowed, without a border.
    let (r, _, _) = island_box(&painted, scale, island).expect("the island paints its box");
    assert!((r - 14.0).abs() < 0.01, "radius {r}");
    // Its four corners are clear: nothing inside paints into them.
    let d = px(1.5);
    for (corner, inside, outside) in [
        (
            "top-left",
            (island.left() + d, island.top() + d),
            (island.left() - d, island.top() + d),
        ),
        (
            "top-right",
            (island.right() - d, island.top() + d),
            (island.right() + d, island.top() + d),
        ),
        (
            "bottom-left",
            (island.left() + d, island.bottom() - d),
            (island.left() - d, island.bottom() - d),
        ),
        (
            "bottom-right",
            (island.right() - d, island.bottom() - d),
            (island.right() + d, island.bottom() - d),
        ),
    ] {
        let at = |p: (Pixels, Pixels)| {
            seen_at(
                &painted,
                scale,
                gpui_kit::point(f32::from(p.0), f32::from(p.1)),
            )
        };
        let (a, b) = (at(inside), at(outside));
        assert!(
            a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 0.01),
            "the Miller island's {corner} corner is clear: {a:?} vs {b:?}"
        );
    }
    // Drawn once: not inline in the pane too.
    let inline = cx
        .update_window(fx.handle, |_, w, _| w.find_all("miller-1").len())
        .unwrap();
    assert_eq!(inline, 1);
    // A split puts the columns back in each pane.
    run(cx, &fx, CommandId::SplitRight);
    assert!(
        find(cx, &fx, "miller-island").is_none(),
        "no island in a split"
    );
    let frame = get_id(cx, &fx, "pane-frame-1");
    let back = get(cx, &fx, "miller-1");
    assert!(back.left() >= frame.left() && back.right() <= frame.right());
    // A flat layout: inline.
    let fx = fixture_with(cx, 1200., DEFAULT_ID, |s| {
        s.show_sidebar = false;
        s.miller_layers = 1;
    });
    assert!(
        find(cx, &fx, "miller-island").is_none(),
        "Default stays inline"
    );
}

/// PIX-4(l) + 4×2 quick-action tile grid: at 140% zoom, the 4×2 tile grid's
/// two rows and the contextual list rows below the 9px divider stack cleanly
/// inside the card with every invariant satisfied.
#[gpui_kit::test]
fn context_menu_rules_take_nine_pixels_between_rows(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, 1200., DEFAULT_ID, |s| s.zoom_level = 140.);
    cx.simulate_window_scale_factor_change(fx.handle, 1.0);
    settle(cx, &fx);
    let row_id = entry(&fx, "notes.md");
    cx.update_window(fx.handle, |_, w, cx| {
        w.right_click(SharedString::from(row_id.clone()), cx)
    })
    .unwrap();
    settle(cx, &fx);
    let top = |cx: &mut TestAppContext, ix: usize| {
        let b = find(cx, &fx, ("menu-row", ix)).unwrap_or_else(|| panic!("menu row {ix}"));
        f32::from(b.top())
    };
    // Below the 4×2 tile grid (0..8), the 9px separator (8) precedes
    // Compress to ZIP (9) and Create Symlink (10) on the 34px WebKit pitch
    // (12.6 + 47.6 = 60.2 at 140%).
    let sep = top(cx, 8);
    let got = [top(cx, 9) - sep, top(cx, 10) - sep];
    let want = [12.6, 60.2];
    for (g, w) in got.iter().zip(want) {
        assert!(
            (g - w).abs() <= 0.5,
            "list rows below grid start at {got:?}, expected {want:?}"
        );
    }
    use common::layout::{self, Axis, Rect, Role, Span};
    let card = Rect::of(find(cx, &fx, "popup-menu").expect("the menu"));
    assert!(
        card.width() >= (276.0_f32 * 1.4).floor(),
        "min-width 276px: {card:?}"
    );
    let inset = 1. + (6. * 1.4f32).round();
    // Vertical stack: the two 4-up tile rows + the separator and list rows.
    let mut surface = cx
        .update_window(fx.handle, |_, w, _| {
            layout::collect(w, "context menu", &["popup-menu"], card, Axis::Y, |id| {
                if id.starts_with("menu-grid-row") {
                    Some(Role::Item)
                } else if let Some(ix) = id.strip_prefix("menu-row").and_then(|rest| {
                    rest.trim_matches(|c: char| !c.is_ascii_digit())
                        .parse::<usize>()
                        .ok()
                }) {
                    (ix >= 8).then_some(Role::Item)
                } else {
                    None
                }
            })
        })
        .unwrap();
    assert!(surface.nodes.len() >= 5, "{:?}", surface.nodes.len());
    surface.spans.push(Span {
        name: "menu rows".into(),
        x0: card.x0 + inset,
        x1: card.x1 - inset,
        rows: surface.nodes.iter().map(|n| n.rect).collect(),
    });
    layout::assert_clean(&surface, "context menu vertical stack at 140%");

    // Horizontal layout within each 4-tile grid row.
    for r in 0usize..2 {
        let row_bounds = Rect::of(find(cx, &fx, ("menu-grid-row", r)).expect("grid row"));
        let row_surface = cx
            .update_window(fx.handle, |_, w, _| {
                layout::collect(
                    w,
                    "context menu grid row",
                    &["popup-menu"],
                    row_bounds,
                    Axis::X,
                    |id| {
                        id.strip_prefix("menu-row")
                            .and_then(|rest| {
                                rest.trim_matches(|c: char| !c.is_ascii_digit())
                                    .parse::<usize>()
                                    .ok()
                            })
                            .filter(|&ix| ix >= r * 4 && ix < (r + 1) * 4)
                            .map(|_| Role::Item)
                    },
                )
            })
            .unwrap();
        assert_eq!(row_surface.nodes.len(), 4, "4 tiles in row {r}");
        layout::assert_clean(&row_surface, &format!("context menu grid row {r} at 140%"));
    }
}

/// `context-menu-island-position.spec.ts` (#1734, #1785): with three tabs
/// over Floating Islands and the preview island beside the panes, a row's
/// menu opens at the pointer and paints above the later preview island,
/// opaque.
#[gpui_kit::test]
fn the_context_menu_opens_at_the_pointer_above_later_islands(cx: &mut TestAppContext) {
    use gpui_kit::test::ClickOptions;
    use gpui_kit::{point, MouseButton};
    let fx = fixture_with(cx, 1200., FLOATING_ISLANDS_ID, |s| {
        s.zoom_level = 100.;
        s.show_preview_pane = true;
        s.preview_pane_position = "right".into();
    });
    run(cx, &fx, CommandId::NewTab);
    run(cx, &fx, CommandId::NewTab);
    let panes = get(cx, &fx, "pane-column");
    let preview = get(cx, &fx, "preview-dock");
    let row_id = entry(&fx, "notes.md");
    let row = get_id(cx, &fx, &row_id);
    let at = point(panes.right() - px(60.), row.center().y);
    let offset = point(at.x - row.left(), at.y - row.top());
    cx.update_window(fx.handle, |_, w, cx| {
        w.click_with_options(
            SharedString::from(row_id.clone()),
            ClickOptions::new()
                .with_button(MouseButton::Right)
                .with_offset(offset),
            cx,
        )
    })
    .unwrap();
    settle(cx, &fx);
    let menu = find(cx, &fx, "popup-menu").expect("the row's menu opened");
    let off = (menu.left() - at.x).abs().max((menu.top() - at.y).abs());
    assert!(off <= px(2.), "at the pointer: {menu:?} vs {at:?}");
    assert!(
        menu.right() > preview.left() + px(20.),
        "the menu overhangs the preview island: {menu:?} {preview:?}"
    );
    let (painted, scale) = quads(cx, &fx);
    let probe = Point::new(f32::from(preview.left()) + 10., f32::from(menu.center().y));
    let on_top = common::paint::top_paint(&painted, scale, probe);
    // The menu's own surface there (a rounded box paints as masked pieces).
    let device = |v: Pixels| (f32::from(v) * scale).round();
    let menu_fill = painted
        .iter()
        .rev()
        .filter(|q| {
            q.bounds.origin.x.0.round() == device(menu.origin.x)
                && q.bounds.origin.y.0.round() == device(menu.origin.y)
        })
        .find_map(|q| common::paint::paint_at(q, scale, probe));
    assert!(
        matches!(menu_fill, Some(common::paint::Paint::Solid(c)) if c.a > 0.999),
        "the menu is opaque: {menu_fill:?}"
    );
    assert_eq!(
        on_top, menu_fill,
        "the menu, not the preview, is on top there"
    );
}

/// `tab-outline-matrix-islands.spec.ts` (`atRestAndHover`): hovering an
/// inactive tab, or the selected one, changes nothing outside that tab:
/// not the selected tab's outline, the seam it cuts into the island, the
/// strip's shade nor any island's shadow. Each frame's quads outside the
/// hovered tab must equal the frame at rest, in light and dark themes and
/// at 100% and 140% zoom.
#[gpui_kit::test]
fn hovering_a_tab_leaves_the_island_seam_and_outline_unchanged(cx: &mut TestAppContext) {
    for (theme, zoom) in [("dark", 100), ("light", 140)] {
        let fx = fixture(cx, 1200., FLOATING_ISLANDS_ID);
        cx.update(|cx| AppState::update_settings(cx, |s| s.theme = theme.into()));
        set_zoom(cx, &fx, zoom);
        run(cx, &fx, CommandId::NewTab);
        run(cx, &fx, CommandId::NewTab);
        cx.update_window(fx.handle, |_, w, cx| w.click(("tab", 1usize), cx))
            .unwrap();
        settle(cx, &fx);
        let outside = |quads: Vec<Quad>, scale: f32, tab: Bounds<Pixels>| -> Vec<String> {
            let tab = common::paint::f32_bounds(tab);
            quads
                .into_iter()
                .filter(|q| {
                    let b = q.bounds;
                    let (l, t) = (b.origin.x.0 / scale, b.origin.y.0 / scale);
                    let (r, bt) = (l + b.size.width.0 / scale, t + b.size.height.0 / scale);
                    !(l >= tab.left() - 0.5
                        && r <= tab.right() + 0.5
                        && t >= tab.top() - 0.5
                        && bt <= tab.bottom() + 0.5)
                })
                .map(|q| format!("{q:?}"))
                .collect()
        };
        let seam = cx.read_entity(&fx.ws, |ws, _| ws.seam_tab_bounds());
        assert!(seam.is_some(), "{theme} {zoom}%: the seam is cut");
        for hovered in [0usize, 1, 2] {
            let tab = get_tab(cx, &fx, hovered);
            // At rest: the pointer away from the strip.
            cx.update_window(fx.handle, |_, w, cx| w.hover("status-bar", cx))
                .unwrap();
            settle(cx, &fx);
            let (q, scale) = quads(cx, &fx);
            let rest_all = q.len();
            let rest = outside(q, scale, tab);
            cx.update_window(fx.handle, |_, w, cx| w.hover(("tab", hovered), cx))
                .unwrap();
            settle(cx, &fx);
            let (q, scale) = quads(cx, &fx);
            let hover_all = q.len();
            let hover = outside(q, scale, tab);
            let case = format!("{theme} {zoom}%: hovering tab {hovered}");
            // The hover took: an inactive tab gains its pill.
            if hovered != 1 {
                assert!(hover_all > rest_all, "{case}: no hover pill");
            }
            assert_eq!(rest.len(), hover.len(), "{case}: quads outside the tab");
            if let Some(i) = (0..rest.len()).find(|&i| rest[i] != hover[i]) {
                panic!(
                    "{case}: changed outside the tab:\n{}\n{}",
                    rest[i], hover[i]
                );
            }
            assert_eq!(
                cx.read_entity(&fx.ws, |ws, _| ws.seam_tab_bounds()),
                seam,
                "{case}: the seam moved"
            );
        }
    }
}

/// `atRestAndHover` with 12 tabs: when the strip overflows, the selected
/// tab scrolls into the viewport and the seam records its box there (the
/// bounds the raster cuts the hole at; the raster itself is
/// `domain::island_seam`'s, tested there).
#[gpui_kit::test]
fn an_overflowing_strip_keeps_the_seam_under_the_selected_tab(cx: &mut TestAppContext) {
    // Shrinking tabs fit 12 in the shell (the WebView's 12 overflow), so
    // open enough to overflow, then select one from the middle.
    let fx = fixture(cx, 680., FLOATING_ISLANDS_ID);
    for _ in 0..39 {
        run(cx, &fx, CommandId::NewTab);
    }
    let viewport = get(cx, &fx, "tab-viewport");
    assert!(
        get_tab(cx, &fx, 0).right() <= viewport.left(),
        "the strip overflows"
    );
    for _ in 0..12 {
        run(cx, &fx, CommandId::PrevTab);
    }
    settle(cx, &fx);
    let tab = get_tab(cx, &fx, 27);
    assert!(
        tab.left() >= viewport.left() && tab.right() <= viewport.right(),
        "the selected tab is scrolled into view: {tab:?} in {viewport:?}"
    );
    let seam = cx
        .read_entity(&fx.ws, |ws, _| ws.seam_tab_bounds())
        .expect("the seam records the selected tab");
    assert_eq!(
        (seam.left(), seam.right(), seam.bottom()),
        (tab.left(), tab.right(), tab.bottom())
    );
}

/// Terminal hides `[data-region="tab"]::before`, which is the hover
/// pill: hovering an inactive tab paints nothing more there. Default's
/// pill shows, with `--radius-sm` corners.
#[gpui_kit::test]
fn the_hover_pill_follows_the_layout(cx: &mut TestAppContext) {
    for (layout, pill) in [(TERMINAL_ID, false), (DEFAULT_ID, true)] {
        let fx = fixture_with(cx, 1200., layout, |s| s.zoom_level = 100.);
        run(cx, &fx, CommandId::NewTab);
        let tab = common::paint::f32_bounds(get_tab(cx, &fx, 0));
        let inside = |cx: &mut TestAppContext| {
            let (q, scale) = quads(cx, &fx);
            q.into_iter()
                .filter(|q| {
                    let b = q.bounds;
                    let mid = gpui_kit::point(
                        (b.origin.x.0 + b.size.width.0 / 2.) / scale,
                        (b.origin.y.0 + b.size.height.0 / 2.) / scale,
                    );
                    // Solid fills only: a hovered title's fade recolours.
                    tab.contains(&mid)
                        && b.size.height.0 / scale > 12.0
                        && q.background.as_solid().is_some()
                })
                .collect::<Vec<_>>()
        };
        cx.update_window(fx.handle, |_, w, cx| w.hover("status-bar", cx))
            .unwrap();
        settle(cx, &fx);
        let rest: Vec<String> = inside(cx).iter().map(|q| format!("{q:?}")).collect();
        cx.update_window(fx.handle, |_, w, cx| w.hover(("tab", 0usize), cx))
            .unwrap();
        settle(cx, &fx);
        let added: Vec<Quad> = inside(cx)
            .into_iter()
            .filter(|q| !rest.contains(&format!("{q:?}")))
            .collect();
        assert_eq!(!added.is_empty(), pill, "{layout}: a hover pill {added:?}");
        if pill {
            let scale = quads(cx, &fx).1;
            let radii: Vec<f32> = added
                .iter()
                .map(|q| q.corner_radii.top_left.0 / scale)
                .collect();
            assert!(
                radii.iter().any(|r| (r - 8.0).abs() < 0.01),
                "{layout}: --radius-sm corners, {radii:?}"
            );
        }
    }
}

/// Review round 4: the section stop's ring is `:focus-visible`'s inset
/// outline on the pane's box (`outline-offset: -2px`), so it follows the
/// box's corners: a split pane's own radius (`--layout-radius`: 14px in
/// Floating Islands, none in Default), and a lone
/// pane's square corners as the pane container's rounded clip cuts them
/// (its radius less its 1px border). The ring covers the box to its outer
/// edge, border included.
#[gpui_kit::test]
fn the_section_ring_follows_the_pane_boxs_corners(cx: &mut TestAppContext) {
    for (layout, lone, split) in [(DEFAULT_ID, 0.0, 0.0), (FLOATING_ISLANDS_ID, 13.0, 14.0)] {
        for is_split in [false, true] {
            let tag = format!("{layout}, split {is_split}");
            let fx = fixture(cx, 1200., layout);
            // The keyboard starts on a list (a split's new pane holds it).
            if is_split {
                run(cx, &fx, CommandId::SplitRight);
            } else {
                click(cx, &fx, entry(&fx, "notes.md"));
            }
            for _ in 0..40 {
                if find(cx, &fx, "pane-section-ring").is_some() {
                    break;
                }
                cx.simulate_keystrokes(fx.handle, "tab");
                settle(cx, &fx);
            }
            let ring = find(cx, &fx, "pane-section-ring")
                .unwrap_or_else(|| panic!("{tag}: Tab reaches the section stop"));
            let pane_box = if is_split {
                ["pane-frame-1", "pane-frame-2"]
                    .into_iter()
                    .filter_map(|id| find(cx, &fx, id))
                    .find(|b| b.contains(&ring.center()))
                    .unwrap_or_else(|| panic!("{tag}: the ring is in a pane"))
            } else {
                get(cx, &fx, "explorer-pane")
            };
            assert!(
                near(ring.left(), f32::from(pane_box.left()))
                    && near(ring.top(), f32::from(pane_box.top()))
                    && near(ring.right(), f32::from(pane_box.right()))
                    && near(ring.bottom(), f32::from(pane_box.bottom())),
                "{tag}: the ring covers the pane box: {ring:?} vs {pane_box:?}"
            );
            let (painted, scale) = quads(cx, &fx);
            let device = |v: Pixels| (f32::from(v) * scale).round();
            let focus = cx.read(|cx| ui::theme::hsla(ui::theme::Tokens::get(cx).t.focus_stroke));
            // GPUI paints a border-only box as masked pieces of one quad.
            let quad = painted
                .iter()
                .rev()
                .find(|q| {
                    let colour = if q.border_widths.top.0 > 0.0 {
                        q.border_color
                    } else {
                        q.background.as_solid().unwrap_or_default()
                    };
                    common::paint::same(colour, focus)
                        && q.bounds.origin.x.0.round() == device(ring.origin.x)
                        && q.bounds.origin.y.0.round() == device(ring.origin.y)
                        && q.bounds.size.width.0.round() == device(ring.size.width)
                })
                .unwrap_or_else(|| panic!("{tag}: the ring is painted at {ring:?}"));
            // An outline paints over the box's content (the bar, the rows).
            for y in [ring.top() + px(40.), ring.center().y] {
                let at = Point::new(f32::from(ring.left()) + 1.0, f32::from(y));
                assert!(
                    matches!(
                        common::paint::top_paint(&painted, scale, at),
                        Some(common::paint::Paint::Solid(c)) if common::paint::same(c, focus)
                    ),
                    "{tag}: the ring is on top at {at:?}"
                );
            }
            let want = if is_split { split } else { lone };
            let r = quad.corner_radii.top_left.0 / scale;
            assert!(
                (r - want).abs() < 0.01,
                "{tag}: the ring's corners {r}px, the box's {want}px"
            );
        }
    }
}

/// One cell of `tab-outline-matrix.ts` on Linux (no material): a layout, a
/// theme and the compact density.
#[derive(Clone, Copy, Debug)]
struct OutlineCell {
    layout: &'static str,
    theme: &'static str,
    compact: bool,
}

const fn outline_cell(layout: &'static str, theme: &'static str, compact: bool) -> OutlineCell {
    OutlineCell {
        layout,
        theme,
        compact,
    }
}

/// `openCell`: a 1100px window in the cell with window controls (so one
/// tab still draws the strip) and `count` tabs, `active` selected.
fn outline_fixture(
    cx: &mut TestAppContext,
    cell: OutlineCell,
    zoom: u32,
    count: usize,
    active: usize,
) -> Fixture {
    let fx = fixture_with(cx, 1100., cell.layout, move |s| {
        s.theme = cell.theme.into();
        s.compact = cell.compact;
        s.show_window_controls = true;
        s.zoom_level = zoom as f64;
    });
    for _ in 1..count {
        run(cx, &fx, CommandId::NewTab);
    }
    cx.update_window(fx.handle, |_, w, cx| w.click(("tab", active), cx))
        .unwrap();
    // The pointer away from the strip.
    cx.update_window(fx.handle, |_, w, cx| w.hover("status-bar", cx))
        .unwrap();
    settle(cx, &fx);
    fx
}

fn outline_tokens(
    cx: &mut TestAppContext,
    fx: &Fixture,
) -> Rc<explorer_gpui::domain::layout::LayoutTokens> {
    cx.update_window(fx.handle, |_, w, cx| ui::layout::tokens(w, cx))
        .unwrap()
}

/// `expectStatic` for a seam drawn as a raster (Default's flat filleted seam,
/// Floating Islands' rounded one),
/// on the pixels the strip paints for this frame's tab and viewport:
///
/// - outline: outside the tab's hole and feet (and the surface's rounded
///   corners), the row under the strip base is the outline's colour, edge
///   to edge;
/// - foot: under the tab's body the raster paints nothing from one row
///   above the base down, so the tab and the surface are one;
/// - shade: below the outline the raster paints only the pockets inside
///   the surface's rounded corners (none where they are square);
/// - shadow: none unless the layout casts one, and then heavier on the
///   tab's right than on its left.
fn expect_outline(cx: &mut TestAppContext, fx: &Fixture, active: usize, what: &str) {
    let lt = outline_tokens(cx, fx);
    assert!(
        ui::layout::raster_seam(&lt),
        "{what}: every owning layout draws the seam raster"
    );
    let zoom = cx.read(|cx| AppState::get(cx).settings.zoom_level as f32 / 100.);
    let (_, device) = quads(cx, fx);
    let bar = get(cx, fx, "title-row");
    let tab = get_tab(cx, fx, active);
    let seam = cx.read_entity(&fx.ws, |ws, _| ws.seam(&lt.tab, zoom, device, bar));
    let scale = zoom * device;
    let stroke = explorer_gpui::domain::island_seam::painted_stroke(scale);
    let p = seam.rasterize(scale, stroke);
    let contour = seam
        .tab
        .unwrap_or_else(|| panic!("{what}: the seam cuts the tab's hole"));
    let left = f32::from(tab.left() - bar.left()) / zoom;
    assert!(
        (contour.left - left).abs() < 0.01,
        "{what}: the hole at {} for the tab at {left}",
        contour.left
    );
    let dev = |css: f32| (css * scale).floor() as i64;
    let base = dev(seam.base);
    // A 1px border as layout paints it: whole device pixels, at least one.
    let thick = (scale.floor() as i64).max(1);
    let (w, h) = (p.width as i64, p.height as i64);
    let corner = dev(seam.surface_radius + 4.);
    let hole = (
        dev(contour.left - contour.fillet - 3.),
        dev(contour.right + contour.fillet + 3.) + 1,
    );
    let at = |x: i64, y: i64| p.at(x as u32, y as u32);
    for x in corner..w - corner {
        if x >= hole.0 && x <= hole.1 {
            continue;
        }
        for y in base..base + thick {
            assert_eq!(at(x, y), seam.edge, "{what}: the outline at ({x}, {y})");
        }
        for y in base + thick..h {
            assert_eq!(
                at(x, y).3,
                0,
                "{what}: shade below the outline at ({x}, {y})"
            );
        }
    }
    for x in dev(contour.left + 2.).max(0)..dev(contour.right - 2.).min(w) {
        for y in base - dev(1.)..h {
            assert_eq!(at(x, y).3, 0, "{what}: the foot at ({x}, {y}) is painted");
        }
    }
    let pocket = (0..corner).any(|x| (base + thick..h).any(|y| at(x, y).3 > 0));
    assert_eq!(
        pocket,
        seam.surface_radius > 0.0,
        "{what}: pockets only inside rounded corners"
    );
    // Beside the tab, where the strip has room on both sides of it.
    let mid = dev((contour.top + seam.base) / 2.);
    let (xl, xr) = (dev(contour.left - 2.), dev(contour.right + 2.));
    if xl >= 0 && xr < w {
        let (l, r) = (at(xl, mid), at(xr, mid));
        if lt.tab.lift.is_none() && lt.tab.key.is_none() {
            assert_eq!(
                (l, r),
                (seam.shade, seam.shade),
                "{what}: flat, no tab shadow"
            );
        } else {
            assert!(
                l != seam.shade && r != seam.shade,
                "{what}: a shadow round the tab"
            );
            assert!(r.0 <= l.0, "{what}: heavier on the right: {r:?} vs {l:?}");
        }
    }
}

/// The matrix's cells on Linux, where no material shows: Default and
/// Floating Islands in both themes, and at compact density Default in both
/// themes and Floating Islands light.
const OUTLINE_CELLS: [OutlineCell; 7] = [
    outline_cell(DEFAULT_ID, "light", false),
    outline_cell(DEFAULT_ID, "dark", false),
    outline_cell(DEFAULT_ID, "light", true),
    outline_cell(DEFAULT_ID, "dark", true),
    outline_cell(FLOATING_ISLANDS_ID, "light", true),
    outline_cell(FLOATING_ISLANDS_ID, "light", false),
    outline_cell(FLOATING_ISLANDS_ID, "dark", false),
];

/// `tab-outline-matrix-default.spec.ts` / `-compact.spec.ts`
/// (`atRestAndHover`, RN-15, RN-14): Default's seam at rest with 1, 3 and
/// 12 tabs, hovering an inactive and the selected tab, and at 125% zoom.
#[gpui_kit::test]
fn the_tab_outline_holds_at_rest_and_on_hover(cx: &mut TestAppContext) {
    for cell in OUTLINE_CELLS {
        for (count, active, zoom) in [(1, 0, 100), (3, 1, 100), (12, 9, 100), (3, 1, 125)] {
            let fx = outline_fixture(cx, cell, zoom, count, active);
            let what = format!("{cell:?} {count} tabs at {zoom}%");
            expect_outline(cx, &fx, active, &what);
            if count == 3 {
                for hovered in [0usize, 1] {
                    cx.update_window(fx.handle, |_, w, cx| w.hover(("tab", hovered), cx))
                        .unwrap();
                    settle(cx, &fx);
                    expect_outline(cx, &fx, active, &format!("{what}, hover {hovered}"));
                }
            }
        }
    }
}

/// `openingAndClosing` and `zoomed` for the flat cells (RN-15, RN-14):
/// the first frame after a tab opens or the selected tab closes, with
/// motion on, keeps the outline, foot and shade, at 100% and 125%.
#[gpui_kit::test]
fn the_tab_outline_holds_while_a_tab_opens_and_closes(cx: &mut TestAppContext) {
    for cell in OUTLINE_CELLS {
        for zoom in [100, 125] {
            for id in [CommandId::NewTab, CommandId::CloseTab] {
                let fx = outline_fixture(cx, cell, zoom, 3, 1);
                cx.update(|cx| cx.set_reduce_motion(false));
                cx.update_window(fx.handle, |_, w, cx| {
                    fx.ws.update(cx, |ws, cx| ws.run(id, w, cx));
                    w.render_frame(cx);
                })
                .unwrap();
                let active = fx.ws.read_with(cx, |ws, _| ws.workspace().active_index());
                expect_outline(cx, &fx, active, &format!("{cell:?} at {zoom}%, {id:?}"));
                cx.update(|cx| cx.set_reduce_motion(true));
            }
        }
    }
}

/// L:1891 (`docs/lessons/1891-islands-tab-accent.md`): the selected tab
/// keeps its 2px accent top in the layouts that draw one, Floating Islands
/// included (its seam takes only the tab's fill).
#[gpui_kit::test]
fn the_selected_tab_keeps_its_accent_top_under_the_island_seam(cx: &mut TestAppContext) {
    for layout in [DEFAULT_ID, FLOATING_ISLANDS_ID] {
        let fx = fixture(cx, 1200., layout);
        set_zoom(cx, &fx, 100);
        run(cx, &fx, CommandId::NewTab);
        let tab = get_tab(cx, &fx, 1);
        let accent = cx.read(|cx| {
            explorer_gpui::ui::theme::hsla(explorer_gpui::ui::theme::Tokens::get(cx).t.accent)
        });
        let (painted, scale) = quads(cx, &fx);
        let device = |v: Pixels| (f32::from(v) * scale).round();
        let top = painted.iter().find(|q| {
            q.bounds.origin.x.0.round() == device(tab.origin.x)
                && q.bounds.origin.y.0.round() == device(tab.origin.y)
                && q.bounds.size.width.0.round() == device(tab.size.width)
                && (q.border_widths.top.0 / scale - 2.0).abs() < 0.25
                && q.border_color == accent
        });
        assert!(top.is_some(), "{layout}: the selected tab's accent top");
    }
}

/// L:2005, `4c7370e92` (`docs/lessons/2005-split-panes-shrink-to-fit.md`):
/// three split panes in an 806px window shrink to fit it side by side;
/// nothing overflows, so nothing scrolls, and clicking a pane leaves every
/// pane where it was (L:1983's reveal has nothing to do).
#[gpui_kit::test]
fn split_panes_shrink_to_fit_a_narrow_window_and_a_click_moves_none(cx: &mut TestAppContext) {
    let fx = fixture(cx, 806., DEFAULT_ID);
    set_zoom(cx, &fx, 100);
    run(cx, &fx, CommandId::SplitRight);
    run(cx, &fx, CommandId::SplitRight);
    let window = window_size(cx, &fx);
    let frames = |cx: &mut TestAppContext| {
        (1..=3)
            .map(|i| {
                find(cx, &fx, SharedString::from(format!("pane-frame-{i}"))).expect("three panes")
            })
            .collect::<Vec<_>>()
    };
    let before = frames(cx);
    for (i, b) in before.iter().enumerate() {
        assert!(
            b.size.width > px(60.),
            "pane {i} keeps a usable width: {b:?}"
        );
        assert!(
            b.left() >= px(0.) && b.right() <= window.width,
            "pane {i} inside the window: {b:?} in {window:?}"
        );
    }
    for pair in before.windows(2) {
        assert!(pair[0].right() <= pair[1].left(), "side by side: {pair:?}");
    }
    let target = SharedString::from("pane-frame-3");
    cx.update_window(fx.handle, |_, w, cx| w.click(target, cx))
        .unwrap();
    settle(cx, &fx);
    assert_eq!(frames(cx), before, "the click moved no pane");
}

/// PX-H11: a box at half a device pixel snaps the way WebKit's
/// `LayoutUnit::round` snaps it, half up. At 140% on a 1x screen the address
/// pill is centred in the bar at y=7.5 (`.explorer-pane`'s 1px border, the
/// bar's 5.6px padding, half of the 43.8 - 42 spare), which the WebView
/// paints from device row 8 (`nav-pill` DOM probe, narrow-list).
#[gpui_kit::test]
fn a_half_pixel_box_snaps_half_up_as_webkit_does(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, 900., DEFAULT_ID, |s| s.zoom_level = 140.);
    cx.simulate_window_scale_factor_change(fx.handle, 1.0);
    cx.run_until_parked();
    let pill = find(cx, &fx, "breadcrumbs").expect("the address pill drawn");
    assert_eq!(f32::from(pill.origin.y), 8.0, "{pill:?}");
    assert_eq!(f32::from(pill.size.height), 42.0, "{pill:?}");
}

/// `+page.svelte` (#2200, #2245): a scrollbar track keeps 1.2 ×
/// `--layout-radius` clear at both ends, so the thumb clears a rounded
/// card's corners even hovered; the flush Default layout keeps the whole
/// length.
#[gpui_kit::test]
fn the_scrollbar_thumb_clears_the_layouts_rounded_corners(cx: &mut TestAppContext) {
    let gap = |cx: &mut TestAppContext, layout: &str| {
        let fx = fixture_with(cx, 1000., layout, |s| s.view_mode = "details".into());
        let root = explorer_gpui::domain::wire::canonicalize(fx._dir.path()).unwrap();
        for i in 0..200 {
            fs::write(root.join(format!("file-{i:03}.txt")), "x").unwrap();
        }
        run(cx, &fx, CommandId::Refresh);
        let bar = get(cx, &fx, "details-vbar");
        let (quads, scale) = quads(cx, &fx);
        let thumb = quads
            .iter()
            .map(|q| {
                (
                    q.bounds.origin.y.0 / scale,
                    q.bounds.size,
                    q.bounds.origin.x.0 / scale,
                )
            })
            .find(|&(_, s, x)| {
                let (w, h) = (s.width.0 / scale, s.height.0 / scale);
                w > 1.4
                    && w < 6.6
                    && x > f32::from(bar.right()) - 12.0
                    && h > 10.0
                    && h < f32::from(bar.size.height) - 1.0
            })
            .unwrap_or_else(|| panic!("{layout}: a thumb in {bar:?}"));
        thumb.0 - f32::from(bar.top())
    };
    let (flush, islands) = (gap(cx, DEFAULT_ID), gap(cx, FLOATING_ISLANDS_ID));
    assert!(flush < 4.0, "Default: the thumb starts {flush}px down");
    assert!(
        (islands - flush - 14.0 * 1.2).abs() < 0.6,
        "Floating Islands: the thumb starts {islands}px down, Default {flush}px"
    );
}

/// Whether each panel title bar drawn is the active one, by its left edge.
fn captions(cx: &mut TestAppContext, fx: &Fixture) -> Vec<(Bounds<Pixels>, bool)> {
    let id = ElementId::from("panel-caption");
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::snapshots(w)
            .iter()
            .filter(|e| e.visible() && e.path().last() == Some(&id))
            .map(|e| (e.bounds(), e.selected() == Some(true)))
            .collect()
    })
    .unwrap()
}

/// Bevel (#2388): each panel has a title bar as wide as its box, and only
/// the focused split pane's is lit; it moves with the focus.
#[gpui_kit::test]
fn bevel_lights_the_title_bar_of_the_focused_pane_only(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, 1200., "bevel", |s| s.zoom_level = 100.);
    run(cx, &fx, CommandId::SplitRight);
    let lit = |cx: &mut TestAppContext, id: &'static str| {
        let frame = find(cx, &fx, id).expect("the pane");
        let own: Vec<_> = captions(cx, &fx)
            .into_iter()
            .filter(|(b, _)| frame.contains(&b.center()))
            .collect();
        assert_eq!(own.len(), 1, "{id}: one title bar");
        let (bar, active) = own[0];
        assert!(
            f32::from(frame.size.width - bar.size.width) <= 8.,
            "{id}: {bar:?} spans {frame:?}"
        );
        active
    };
    assert_eq!(
        (lit(cx, "pane-frame-1"), lit(cx, "pane-frame-2")),
        (false, true)
    );
    let first = get(cx, &fx, "pane-frame-1");
    cx.update_window(fx.handle, |_, w, cx| {
        let at = gpui_kit::point(first.size.width / 2., first.size.height / 2.);
        w.click_at("pane-frame-1", at, cx)
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(
        (lit(cx, "pane-frame-1"), lit(cx, "pane-frame-2")),
        (true, false)
    );
}

/// Bevel's bars stand in a strip of their own with an arrow button at each
/// end, which scrolls a step and stops at the ends of the content.
#[gpui_kit::test]
fn bevel_scrolls_by_its_arrow_buttons_and_stops_at_the_ends(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, 1200., "bevel", |s| s.zoom_level = 100.);
    let root = explorer_gpui::domain::wire::canonicalize(fx._dir.path()).unwrap();
    for i in 0..60 {
        fs::write(root.join(format!("file-{i:02}.txt")), "x").unwrap();
    }
    run(cx, &fx, CommandId::Refresh);
    let row =
        |cx: &mut TestAppContext| find(cx, &fx, SharedString::from(entry(&fx, "file-08.txt")));
    let top = row(cx).expect("the row").top();
    let strip = cx
        .update_window(fx.handle, |_, w, _| {
            w.within("details-vbar").find("scrollbar-strip").bounds()
        })
        .unwrap();
    assert_eq!(strip.size.width, px(16.));
    let (up, down) = (get(cx, &fx, "scroll-up"), get(cx, &fx, "scroll-down"));
    assert!(
        near(up.top(), f32::from(strip.top())) && near(down.bottom(), f32::from(strip.bottom()))
    );

    click(cx, &fx, "scroll-up");
    assert_eq!(row(cx).unwrap().top(), top, "already at the top");
    click(cx, &fx, "scroll-down");
    assert_eq!(row(cx).unwrap().top(), top - px(48.), "one step down");
    click(cx, &fx, "scroll-up");
    assert_eq!(row(cx).unwrap().top(), top, "and back");
    for _ in 0..60 {
        click(cx, &fx, "scroll-down");
    }
    let last = find(cx, &fx, SharedString::from(entry(&fx, "report.pdf"))).expect("the last row");
    assert!(
        last.bottom() <= strip.bottom() && last.bottom() >= strip.bottom() - px(60.),
        "stops with the last row in view: {last:?} in {strip:?}"
    );
}

/// An open List card in Bevel is cut off plainly, its scrollbar whole, and
/// its grip and "+N more" button stand on its lower edge; a soft layout fades
/// it out instead.
#[gpui_kit::test]
fn a_bevel_card_has_a_hard_edge_with_its_controls_on_it(cx: &mut TestAppContext) {
    for (layout, soft) in [("bevel", false), (DEFAULT_ID, true)] {
        let fx = fixture_with(cx, 1200., layout, |s| s.zoom_level = 100.);
        let root = explorer_gpui::domain::wire::canonicalize(fx._dir.path()).unwrap();
        for i in 0..15 {
            fs::write(root.join(format!("Documents/file-{i:02}.txt")), "x").unwrap();
        }
        run(cx, &fx, CommandId::ViewList);
        let docs = explorer_gpui::domain::wire::to_wire(&root.join("Documents"));
        let id = |what: &str| SharedString::from(format!("{what}-{docs}"));
        click(cx, &fx, id("caret"));
        let card = find(cx, &fx, id("list-card")).expect("the card");
        assert_eq!(
            find(cx, &fx, id("list-card-fade-bottom")).is_some(),
            soft,
            "{layout}: the fade"
        );
        if !soft {
            for control in ["list-grip", "list-more"] {
                let b = find(cx, &fx, id(control)).expect(control);
                assert!(
                    near(b.center().y, f32::from(card.bottom())),
                    "{control} {b:?} on {card:?}"
                );
            }
        }
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }
}

/// Bevel's preview has the file's name and kind in a bar as wide as the
/// pane, the kind in plain words, and its details in another under it.
#[gpui_kit::test]
fn bevel_heads_the_preview_with_a_bar_and_plain_words(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, 1200., "bevel", |s| {
        s.zoom_level = 100.;
        s.show_preview_pane = true;
    });
    let notes = SharedString::from(entry(&fx, "notes.md"));
    click(cx, &fx, notes);
    settle(cx, &fx);
    let texts: Vec<String> = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .iter()
                .filter(|t| t.path().contains(&ElementId::from("preview-type")))
                .map(|t| t.text().to_string())
                .collect()
        })
        .unwrap();
    assert_eq!(texts, ["Markdown Document"]);
    let (head, info) = (get(cx, &fx, "preview-header"), get(cx, &fx, "preview-info"));
    assert!(
        near(head.left(), f32::from(info.left())) && near(head.right(), f32::from(info.right()))
    );
}

/// A scroller whose content is first measured as it is laid out (Markdown,
/// in the preview) shows its bar at once, without another reason to redraw,
/// and does not redraw for ever.
#[gpui_kit::test]
fn a_bar_shows_as_soon_as_its_content_is_measured(cx: &mut TestAppContext) {
    use gpui_kit::{
        div, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _,
        Styled as _,
    };
    struct Scroller {
        scroll: gpui_kit::ScrollHandle,
        height: f32,
    }
    impl gpui_kit::Render for Scroller {
        fn render(
            &mut self,
            _: &mut gpui_kit::Window,
            cx: &mut gpui_kit::Context<Self>,
        ) -> impl gpui_kit::IntoElement {
            let tk = explorer_gpui::ui::theme::Tokens::get(cx);
            let list = div()
                .id("list")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(div().h(px(self.height)));
            let list = explorer_gpui::ui::scrollbar::with_vertical(list, "bar", &self.scroll, &tk);
            // Clear of the pointer, whose hover redraws too.
            div().size_full().p(px(50.)).child(list)
        }
    }
    // `ui::init` starts work on the platform runtime, which wakes GPUI's
    // scheduler from its own threads.
    cx.executor().allow_parking();
    let handle = cx.update(|cx| {
        ui::init(AppState::new(None), cx);
        cx.set_reduce_motion(true);
        cx.open_window(WindowOptions::default(), move |_, cx| {
            cx.new(|_| Scroller {
                scroll: Default::default(),
                height: 20.,
            })
        })
        .expect("window")
    });
    // How many callbacks waited for the next frame: a redraw is one.
    let frame = |cx: &mut TestAppContext| {
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, w, cx| w.simulate_next_frame(cx))
            .unwrap()
    };
    let rest = |cx: &mut TestAppContext| (0..5).map(|_| frame(cx)).last();
    assert_eq!(rest(cx), Some(0), "at rest");
    handle
        .update(cx, |view, _, cx| {
            view.height = 5000.;
            cx.notify();
        })
        .unwrap();
    assert!(
        frame(cx) > 0,
        "the frame that finds the overflow asks for another"
    );
    assert_eq!(rest(cx), Some(0), "at rest again");
    let strip = cx.update_window(handle.into(), |_, w, _| {
        w.try_find("scrollbar-strip").is_some()
    });
    assert!(strip.unwrap(), "the bar");
}

/// Like Terminal, Bevel suggests an icon pack only while Icon Theme follows
/// the colour theme, and colours nothing but the chrome: the theme stays.
#[gpui_kit::test]
fn bevel_suggests_pixel_icons_and_keeps_the_colour_theme(cx: &mut TestAppContext) {
    use explorer_gpui::domain::file_icons::IconPack;
    use explorer_gpui::ui::theme::Tokens;
    let mut drawn = |choice: &'static str| {
        let fx = fixture_with(cx, 1200., "bevel", move |s| {
            s.icon_theme = choice.into();
            s.theme = "nord".into();
        });
        cx.update_window(fx.handle, |_, w, cx| {
            let tk = Tokens::in_window(w, cx);
            assert!(tk.t.dark, "still Nord");
            assert!(tk.bevel.is_some());
            tk.icon_pack
        })
        .unwrap()
    };
    assert_eq!(drawn("default"), IconPack::Pixel);
    assert_eq!(drawn("material"), IconPack::Material);
}

/// A menu under Bevel lights one row: the one last pointed at or stepped to.
#[gpui_kit::test]
fn bevel_menus_light_one_row_whichever_input_moved_last(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, 1200., "bevel", |s| s.zoom_level = 100.);
    let row_id = SharedString::from(entry(&fx, "notes.md"));
    cx.update_window(fx.handle, |_, w, cx| w.right_click(row_id, cx))
        .unwrap();
    settle(cx, &fx);
    let lit = |cx: &mut TestAppContext| {
        let accent = cx.read(|cx| {
            explorer_gpui::ui::theme::hsla(explorer_gpui::ui::theme::Tokens::get(cx).t.accent)
        });
        let (painted, scale) = quads(cx, &fx);
        (0..12)
            .filter(|&ix| {
                find(cx, &fx, ("menu-row", ix as usize))
                    .and_then(|b| fill_of(&painted, scale, b))
                    .is_some_and(|q| q.background.as_solid() == Some(accent))
            })
            .collect::<Vec<i32>>()
    };
    cx.update_window(fx.handle, |_, w, cx| w.hover(("menu-row", 3usize), cx))
        .unwrap();
    settle(cx, &fx);
    assert_eq!(lit(cx), [3], "under the pointer");
    cx.simulate_keystrokes(fx.handle, "down");
    settle(cx, &fx);
    let keyed = lit(cx);
    assert!(
        keyed.len() == 1 && keyed != [3],
        "the keyboard's: {keyed:?}"
    );
    cx.update_window(fx.handle, |_, w, cx| w.hover(("menu-row", 4usize), cx))
        .unwrap();
    settle(cx, &fx);
    assert_eq!(lit(cx), [4], "the pointer again");
}

/// A confirmation under Bevel names itself once, in its title bar.
#[gpui_kit::test]
fn bevel_dialogs_say_their_title_once(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, 1200., "bevel", |s| {
        s.zoom_level = 100.;
        s.confirm_delete = true;
    });
    click(cx, &fx, SharedString::from(entry(&fx, "notes.md")));
    run(cx, &fx, CommandId::PermanentDelete);
    let titles = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| t.visible() && t.text().ends_with('?'))
                .count()
        })
        .unwrap();
    assert_eq!(titles, 1);
    assert!(find(cx, &fx, "modal-icon").is_some(), "the icon stays");
}

/// #2005, #2634: in a narrow window the Miller island gives way to the file
/// list as columns inside the pane do, and comes back to its width with room.
#[gpui_kit::test]
fn a_narrow_window_shrinks_the_miller_island_before_the_list(cx: &mut TestAppContext) {
    for (window, preview, shrinks) in [
        (760., false, true),
        (1400., false, false),
        (1100., true, true),
    ] {
        let fx = fixture_with(cx, window, FLOATING_ISLANDS_ID, move |s| {
            s.miller_layers = 1;
            s.miller_width = 380.;
            s.show_preview_pane = preview;
        });
        let island = find(cx, &fx, "miller-island").expect("the island");
        let pane = get(cx, &fx, "pane-column");
        let case = format!("{window}: {island:?} {pane:?}");
        assert!(near(pane.left() - island.right(), 8.0), "{case}");
        assert_eq!(island.size.width < px(370.), shrinks, "{case}");
        assert!(island.size.width >= px(119.), "{case}");
        assert!(pane.size.width >= px(200.), "{case}");
    }
}

/// #2628: Frame hides the tab strip for a lone tab even with window controls
/// on, placing the controls in the top-right notch, the address bar in the
/// top-left notch, and the status bar in the bottom-right notch. Opening a
/// second tab reveals the tab strip and moves window controls up to it.
#[gpui_kit::test]
fn frame_places_address_bar_status_bar_and_single_tab_controls_in_notches(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, 1280., "frame", |s| {
        s.zoom_level = 100.;
        s.show_window_controls = true;
        s.show_status_bar = true;
        s.show_address_bar = true;
    });
    assert!(
        find(cx, &fx, "title-bar").is_none(),
        "one tab in Frame hides the title bar even with window controls on"
    );
    let pane = get(cx, &fx, "pane-column");
    let nav = get(cx, &fx, "nav-bar");
    let status = get(cx, &fx, "status-bar");
    assert!(
        nav.top() >= pane.top() - px(1.) && nav.left() >= pane.left() - px(1.),
        "nav bar sits inside the pane's top-left notch: nav={nav:?} pane={pane:?}"
    );
    assert!(
        nav.size.width < pane.size.width * 0.85,
        "nav bar hugs its contents instead of spanning the full pane: nav={nav:?} pane={pane:?}"
    );
    assert!(
        status.bottom() <= pane.bottom() + px(1.) && status.right() <= pane.right() + px(1.),
        "status bar sits in the focused pane's bottom-right notch: status={status:?} pane={pane:?}"
    );
    let ctrls = get(cx, &fx, "window-controls");
    assert!(
        ctrls.top() >= pane.top() - px(1.) && ctrls.right() <= pane.right() + px(1.),
        "single-tab controls sit in the pane's top-right notch: ctrls={ctrls:?} pane={pane:?}"
    );

    // Editing the address bar in notch mode keeps a usable input width.
    run(cx, &fx, CommandId::FocusAddressBar);
    settle(cx, &fx);
    let edit = get(cx, &fx, "address-bar-edit");
    assert!(
        edit.size.width >= px(200.),
        "notch address edit field keeps a usable width: {edit:?}"
    );
    cx.dispatch_keystroke(fx.handle, gpui_kit::Keystroke::parse("escape").unwrap());
    settle(cx, &fx);

    // Opening a second tab reveals the tab strip and moves window controls to it.
    run(cx, &fx, CommandId::NewTab);
    settle(cx, &fx);
    let bar = find(cx, &fx, "title-bar").expect("two tabs show the tab strip");
    let ctrls = get(cx, &fx, "window-controls");
    assert!(
        ctrls.bottom() <= bar.bottom() + px(2.),
        "with two tabs, window controls move up to the tab strip: ctrls={ctrls:?} bar={bar:?}"
    );
}

/// #2692: pressing the folder name in Frame's address notch opens the field
/// for typing a path, and the notch glides out to its width and back.
#[gpui_kit::test]
fn frame_address_notch_glides_to_the_width_for_typing_and_back(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, 1280., "frame", |s| s.zoom_level = 100.);
    settle(cx, &fx);
    let width = |cx: &mut TestAppContext| get(cx, &fx, "nav-bar").size.width;
    let frames = |cx: &mut TestAppContext| -> Vec<Pixels> {
        (0..40)
            .map(|_| {
                let shown = width(cx);
                cx.executor()
                    .advance_clock(std::time::Duration::from_millis(16));
                cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
                    .unwrap();
                shown
            })
            .collect()
    };
    let rest = width(cx);
    cx.update(|cx| cx.set_reduce_motion(false));

    run(cx, &fx, CommandId::FocusAddressBar);
    let out = frames(cx);
    let wide = *out.last().unwrap();
    assert!(wide > rest + px(60.), "{rest:?} to {wide:?}");
    assert!(
        near(out[0], f32::from(rest)),
        "starts where it was: {out:?}"
    );
    assert!(out.windows(2).all(|w| w[1] >= w[0] - px(0.5)), "{out:?}");
    assert!(
        out.iter()
            .filter(|w| **w > rest + px(5.) && **w < wide - px(5.))
            .count()
            >= 4,
        "in steps: {out:?}"
    );

    cx.dispatch_keystroke(fx.handle, gpui_kit::Keystroke::parse("escape").unwrap());
    let back = frames(cx);
    assert!(back[0] > wide - px(20.), "{back:?}");
    assert!(back.windows(2).all(|w| w[1] <= w[0] + px(0.5)), "{back:?}");
    assert_eq!(*back.last().unwrap(), rest, "{back:?}");
}

/// #2628: In split panes, Frame's status bar notch lives on the focused pane
/// and moves with focus.
#[gpui_kit::test]
fn frame_moves_status_notch_with_focus_in_split_panes(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, 1280., "frame", |s| {
        s.zoom_level = 100.;
        s.show_status_bar = true;
    });
    run(cx, &fx, CommandId::SplitRight);
    settle(cx, &fx);
    let status_right = get(cx, &fx, "status-bar");
    // After SplitRight the right pane is focused, so the status bar sits on the right half.
    assert!(
        status_right.left() > px(500.),
        "focused right pane holds the status notch: {status_right:?}"
    );
    run(cx, &fx, CommandId::FocusNextPane);
    settle(cx, &fx);
    let status_left = get(cx, &fx, "status-bar");
    assert!(
        status_left.right() < status_right.right() - px(100.),
        "status notch moves to the left pane on focus change: left={status_left:?} right={status_right:?}"
    );
}

/// #2628: With the address bar hidden in split panes, Frame shows folder titles
/// in the top-left notches, and preview headers sit in the preview's notch.
#[gpui_kit::test]
fn frame_shows_titles_and_preview_header_in_notches(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, 1280., "frame", |s| {
        s.zoom_level = 100.;
        s.show_address_bar = false;
        s.show_folder_title = true;
        s.show_preview_pane = true;
    });
    run(cx, &fx, CommandId::SplitRight);
    settle(cx, &fx);
    assert!(find(cx, &fx, "nav-bar").is_none());
    let preview = get(cx, &fx, "preview-dock");
    let header = get(cx, &fx, "preview-header");
    assert!(
        header.top() <= preview.top() + px(2.),
        "the preview header sits in its notch: {header:?} {preview:?}"
    );
}

/// #2699: a folder's title alone in Frame's top edge takes less of it than
/// the address bar or the window's buttons do, with and without panels
/// beside the files, and stays within its notch.
#[gpui_kit::test]
fn frame_files_start_higher_under_a_title_than_under_an_address_bar(cx: &mut TestAppContext) {
    for miller in [0, 1] {
        let mut top = |address: bool, controls: bool| {
            let fx = fixture_with(cx, 1280., "frame", move |s| {
                s.zoom_level = 100.;
                s.miller_layers = miller;
                s.show_address_bar = address;
                s.show_window_controls = controls;
            });
            let pane = get(cx, &fx, "pane-column");
            let first = match miller {
                0 => "details-header".into(),
                _ => {
                    let pane = cx.read(|cx| fx.ws.read(cx).workspace().active_pane());
                    format!("miller-col-{pane}-0")
                }
            };
            let files = find(cx, &fx, SharedString::from(first)).unwrap().top() - pane.top();
            if !address {
                let id = format!(
                    "pane-title-{}",
                    cx.read(|cx| fx.ws.read(cx).workspace().active_pane())
                );
                let title = find(cx, &fx, SharedString::from(id)).expect("the title");
                assert!(title.top() >= pane.top(), "{title:?} {pane:?}");
                assert!(
                    title.bottom() - pane.top() <= files,
                    "{miller} {title:?} {pane:?} {files:?}"
                );
            }
            f32::from(files)
        };
        let (title, address, buttons) = (top(false, false), top(true, false), top(false, true));
        assert_eq!(address - title, 14., "{miller} Miller columns");
        assert_eq!(buttons, address, "{miller} Miller columns");
    }
}

/// #2705: Frame's files run down to the opening's edge beside the status
/// bar's notch, and the last one still comes clear of it from the keyboard,
/// with and without Miller columns beside them.
#[gpui_kit::test]
fn frame_files_run_down_beside_the_status_bar_and_end_above_it(cx: &mut TestAppContext) {
    for (miller, view) in [
        (0, CommandId::ViewTiles),
        (1, CommandId::ViewTiles),
        (0, CommandId::ViewDetails),
    ] {
        let fx = fixture_with(cx, 900., "frame", move |s| {
            s.zoom_level = 100.;
            s.miller_layers = miller;
        });
        let root = explorer_gpui::domain::wire::canonicalize(fx._dir.path()).unwrap();
        for i in 0..80 {
            fs::write(root.join(format!("z{i:02}.txt")), "x").unwrap();
        }
        run(cx, &fx, CommandId::Refresh);
        run(cx, &fx, view);
        let status = get(cx, &fx, "status-bar");
        let entries = |cx: &mut TestAppContext| -> Vec<Bounds<Pixels>> {
            cx.update_window(fx.handle, |_, w, _| {
                (0..80)
                    .filter_map(|i| {
                        let file = root.join(format!("z{i:02}.txt"));
                        let path = explorer_gpui::domain::wire::to_wire(&file);
                        let id = SharedString::from(format!("entry-{path}"));
                        w.try_find(id).map(|e| e.bounds())
                    })
                    .collect()
            })
            .unwrap()
        };
        let low = entries(cx).iter().map(|b| b.bottom()).max().unwrap();
        assert!(low > status.top() + px(8.), "{view:?}: {low:?} {status:?}");

        let pane = cx.read(|cx| fx.ws.read(cx).active_pane());
        cx.update_window(fx.handle, |_, w, cx| {
            let focus = pane.read(cx).focus_handle_ref().clone();
            focus.focus(w, cx);
        })
        .unwrap();
        cx.simulate_keystrokes(fx.handle, "ctrl-end");
        settle(cx, &fx);
        let last = entries(cx).pop().unwrap();
        assert!(
            last.bottom() <= status.top() + px(1.),
            "{view:?}: {last:?} {status:?}"
        );
        assert!(last.bottom() > status.top() - px(60.), "{view:?}: {last:?}");
    }
}

/// #2700: in a split each of Frame's panes is one opening: its Miller
/// column meets its files, and the strip between them still resizes it. A
/// lone pane keeps them apart.
#[gpui_kit::test]
fn frame_miller_column_shares_its_panes_opening_in_a_split(cx: &mut TestAppContext) {
    for address in [true, false] {
        let fx = fixture_with(cx, 1600., "frame", move |s| {
            s.zoom_level = 100.;
            s.miller_layers = 1;
            s.show_address_bar = address;
        });
        let gap = |cx: &mut TestAppContext, pane: u64| {
            let column = SharedString::from(format!("miller-col-{pane}-0"));
            let column = find(cx, &fx, column).expect("the Miller column");
            let files = cx
                .update_window(fx.handle, |_, w, _| {
                    (w.find_all("details-header").iter())
                        .map(|e| e.bounds())
                        .filter(|b| b.left() >= column.right() - px(1.))
                        .min_by(|a, b| a.left().partial_cmp(&b.left()).unwrap())
                })
                .unwrap()
                .expect("its files");
            (column, files, f32::from(files.left() - column.right()))
        };
        let (_, _, lone) = gap(cx, 1);
        run(cx, &fx, CommandId::SplitRight);
        for pane in [1, 2] {
            let (column, files, split) = gap(cx, pane);
            assert!(
                near(px(lone - split), 9.),
                "{lone} {split}: a line for the frame"
            );
            // The column runs on beside the status bar, to the pane's foot.
            let frame = find(cx, &fx, SharedString::from(format!("pane-frame-{pane}"))).unwrap();
            assert!(
                near(frame.bottom(), column.bottom().into()),
                "{frame:?} {column:?}"
            );
            // A title ends over the column, so the files start at the top.
            if !address {
                assert!(files.top() <= frame.top() + px(2.), "{frame:?} {files:?}");
            }
        }
    }
}

/// #2628: in a narrow split the address bar ends before the window's buttons
/// and still shows the folder it is in.
#[gpui_kit::test]
fn frame_address_bar_gives_way_to_the_window_controls(cx: &mut TestAppContext) {
    for window in [800., 900.] {
        let fx = fixture_with(cx, window, "frame", |s| {
            s.zoom_level = 100.;
            s.show_window_controls = true;
            s.show_address_bar = true;
        });
        let root = explorer_gpui::domain::wire::canonicalize(fx._dir.path()).unwrap();
        let docs = explorer_gpui::domain::wire::to_wire(&root.join("Documents"));
        cx.update(|cx| {
            let pane = fx.ws.read(cx).active_pane();
            pane.update(cx, |p, cx| p.navigate(&docs, cx));
        });
        run(cx, &fx, CommandId::SplitRight);
        settle(cx, &fx);
        let controls = get(cx, &fx, "window-controls");
        let (bars, last) = cx
            .update_window(fx.handle, |_, w, _| {
                let bars: Vec<_> = (w.find_all("nav-bar").iter())
                    .map(|bar| bar.bounds())
                    .collect();
                let last = (0..32)
                    .flat_map(|i| w.find_all(SharedString::from(format!("crumb-{i}"))))
                    .map(|crumb| crumb.bounds())
                    .max_by(|a, b| a.right().partial_cmp(&b.right()).unwrap())
                    .expect("a crumb");
                (bars, last)
            })
            .unwrap();
        let case = format!("{window}: {bars:?} {last:?} {controls:?}");
        assert_eq!(bars.len(), 2, "{case}");
        assert!(bars.iter().all(|b| b.right() <= controls.left()), "{case}");
        assert!(last.size.width >= px(40.), "{case}");
        assert!(last.right() <= controls.left(), "{case}");

        // So does the field for typing a path.
        run(cx, &fx, CommandId::FocusAddressBar);
        settle(cx, &fx);
        let edit = get(cx, &fx, "address-bar-edit");
        assert!(edit.size.width >= px(100.), "{case} {edit:?}");
        assert!(edit.right() <= controls.left(), "{case} {edit:?}");
    }
}

/// #2628: With inline Miller columns enabled in Frame, both the Miller column
/// and the main file list keep non-zero height inside the cutout overlay.
#[gpui_kit::test]
fn frame_miller_columns_render_visible_openings(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, 1280., "frame", |s| {
        s.zoom_level = 100.;
        s.miller_layers = 1;
        s.show_preview_pane = true;
    });
    settle(cx, &fx);
    let pane = get(cx, &fx, "explorer-pane");
    assert!(
        pane.size.height > px(200.),
        "pane with inline Miller keeps full height: {pane:?}"
    );
    let miller = find(cx, &fx, "miller-col-1-0").expect("Miller column renders");
    assert!(
        miller.size.height > px(200.) && miller.size.width > px(80.),
        "Miller column opening is visible: {miller:?}"
    );
    let header = find(cx, &fx, "details-header").expect("Details column header renders");
    assert!(
        header.size.height > px(10.) && header.left() >= miller.right() - px(1.),
        "file list opening sits beside the Miller column: header={header:?} miller={miller:?}"
    );
}

/// #2628: a status bar wider than the file list keeps off the columns
/// beside it.
#[gpui_kit::test]
fn frame_status_bar_keeps_off_the_miller_columns(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, 700., "frame", |s| {
        s.zoom_level = 100.;
        s.miller_layers = 2;
        s.show_status_bar = true;
    });
    run(cx, &fx, CommandId::SplitRight);
    run(cx, &fx, CommandId::SelectAll);
    settle(cx, &fx);
    let status = get(cx, &fx, "status-bar");
    let columns = cx
        .update_window(fx.handle, |_, w, _| {
            (0..8)
                .flat_map(|i| (0..3).map(move |c| format!("miller-col-{i}-{c}")))
                .flat_map(|id| w.find_all(SharedString::from(id)))
                .map(|column| column.bounds().right())
                .max_by(|a, b| a.partial_cmp(b).unwrap())
                .expect("the columns show")
        })
        .unwrap();
    assert!(status.left() >= columns, "{status:?} {columns:?}");
}

/// #2677: without an address bar to hold it, Ctrl+F's box floats in the
/// top-right corner of the active pane, filters it and closes on Escape.
#[gpui_kit::test]
fn the_filter_floats_over_a_pane_without_an_address_bar(cx: &mut TestAppContext) {
    for (layout, split) in [
        ("default", false),
        ("default", true),
        ("frame", false),
        ("frame", true),
    ] {
        let fx = fixture_with(cx, 1100., layout, |s| {
            s.zoom_level = 100.;
            s.show_address_bar = false;
            s.miller_layers = 1;
        });
        if split {
            run(cx, &fx, CommandId::SplitRight);
        }
        let listed = |cx: &mut TestAppContext| {
            fx.ws
                .read_with(cx, |ws, cx| ws.active_pane().read(cx).state.len())
        };
        let all = listed(cx);
        let case = format!("{layout}, split: {split}");
        cx.simulate_keystrokes(fx.handle, "ctrl-f");
        cx.simulate_input(fx.handle, "docum");
        settle(cx, &fx);
        assert_eq!(listed(cx), 1, "{case}: of {all}");
        let filter = find(cx, &fx, "filter-bar").unwrap_or_else(|| panic!("{case}: the box"));
        let panes = get(cx, &fx, "pane-column");
        let right = f32::from(panes.right() - filter.right());
        assert!((0. ..24.).contains(&right), "{case}: {filter:?} {panes:?}");
        if split {
            assert!(filter.left() > panes.center().x, "{case}: {filter:?}");
        }
        if let Some(controls) = find(cx, &fx, "window-controls") {
            assert!(filter.top() >= controls.bottom(), "{case}: {filter:?}");
        }
        cx.simulate_keystrokes(fx.handle, "escape");
        settle(cx, &fx);
        assert!(find(cx, &fx, "filter-bar").is_none(), "{case}");
        assert_eq!(listed(cx), all, "{case}: the listing is back");
    }
}

/// #2628: Frame's status notch says when tiles hide their names, as the other
/// layouts' status bar does (#2262).
#[gpui_kit::test]
fn frame_says_that_tiles_hide_their_names(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, 1280., "frame", |s| {
        s.zoom_level = 100.;
        s.tile_names = false;
    });
    // Only a folder with pictures hides them.
    fs::write(fx._dir.path().join("Pictures/photo.png"), "x").unwrap();
    let pictures = explorer_gpui::domain::wire::canonicalize(fx._dir.path().join("Pictures"));
    let pictures = explorer_gpui::domain::wire::to_wire(&pictures.unwrap());
    cx.update(|cx| {
        let pane = fx.ws.read(cx).active_pane();
        pane.update(cx, |p, cx| p.navigate(&pictures, cx));
    });
    run(cx, &fx, CommandId::ViewTiles);
    settle(cx, &fx);
    let status = get(cx, &fx, "status-bar");
    let hint = get(cx, &fx, "status-names-hidden");
    assert!(status.contains(&hint.center()), "{hint:?} {status:?}");
}

/// #2628: in Frame the breadcrumbs give way to an open filter, which keeps
/// its width.
#[gpui_kit::test]
fn frame_breadcrumbs_make_room_for_the_filter(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, 900., "frame", |s| {
        s.zoom_level = 100.;
        s.show_address_bar = true;
    });
    let root = explorer_gpui::domain::wire::canonicalize(fx._dir.path()).unwrap();
    let deep = root.join("Documents/a long folder name/another long folder name/the last one");
    fs::create_dir_all(&deep).unwrap();
    cx.update(|cx| {
        let pane = fx.ws.read(cx).active_pane();
        let deep = explorer_gpui::domain::wire::to_wire(&deep);
        pane.update(cx, |p, cx| p.navigate(&deep, cx));
    });
    settle(cx, &fx);
    run(cx, &fx, CommandId::FilterCurrentDir);
    settle(cx, &fx);
    let filter = get(cx, &fx, "filter-bar");
    let crumbs = get(cx, &fx, "breadcrumbs");
    assert!(filter.size.width >= px(219.), "{filter:?}");
    assert!(crumbs.right() <= filter.left(), "{crumbs:?} {filter:?}");
}

/// Opens `name` from the fixture and clicks the crumb of the folder it shows.
fn click_current_crumb(cx: &mut TestAppContext, fx: &Fixture, folder: &str) {
    cx.update(|cx| {
        let pane = fx.ws.read(cx).active_pane();
        pane.update(cx, |p, cx| p.navigate(folder, cx));
    });
    settle(cx, fx);
    let current = (0..32)
        .map(|i| SharedString::from(format!("crumb-{i}")))
        .rfind(|id| find(cx, fx, id.clone()).is_some())
        .expect("a crumb");
    cx.update_window(fx.handle, |_, w, cx| w.click(current, cx))
        .unwrap();
    settle(cx, fx);
}

/// #2628: Frame's address bar is as wide as its crumbs, so the folder you are
/// in is what opens it for typing. Other layouts have bar to press beside the
/// crumbs, and there that crumb stays a link.
#[gpui_kit::test]
fn frame_types_a_path_from_a_click_on_the_current_folder(cx: &mut TestAppContext) {
    for layout in [FLOATING_ISLANDS_ID, "frame"] {
        let fx = fixture_with(cx, 1100., layout, |s| {
            s.zoom_level = 100.;
            s.show_address_bar = true;
        });
        let root = explorer_gpui::domain::wire::canonicalize(fx._dir.path()).unwrap();
        let wire = |name: &str| explorer_gpui::domain::wire::to_wire(&root.join(name));
        let (documents, pictures) = (wire("Documents"), wire("Pictures"));
        click_current_crumb(cx, &fx, &documents);
        let typing = find(cx, &fx, "address-bar-edit").is_some();
        assert_eq!(typing, layout == "frame", "{layout}");
        if !typing {
            continue;
        }
        // The path is selected, so typing replaces it.
        cx.simulate_input(fx.handle, &pictures);
        settle(cx, &fx);
        cx.simulate_keystrokes(fx.handle, "enter");
        settle(cx, &fx);
        let shown = fx.ws.read_with(cx, |ws, cx| {
            ws.active_pane().read(cx).state.path().to_string()
        });
        assert_eq!(shown, pictures);
    }
}

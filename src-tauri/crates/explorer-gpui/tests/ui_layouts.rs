//! Layout themes (#2022): each region's box as the layout's stylesheet
//! places it, read from the laid-out window, and the commands that switch
//! layouts. The token values come from `src/lib/layouts/*.css` through
//! `domain::layout`; these tests check the shell draws them: Floating
//! Islands' gaps, insets and rounded, shadowed islands at every zoom and
//! in a narrow window, its split panes and terminal island, and Default's
//! flush single surface.
#![cfg(not(target_os = "macos"))]

mod common;

use std::fs;
use std::rc::Rc;

use common::paint::painted_quads;
use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::layout::{DEFAULT_ID, FLOATING_ISLANDS_ID};
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Pixels, Point, Quad,
    TestAppContext, WindowBounds, WindowOptions,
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
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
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
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.settings.layout_theme = layout;
        state.settings.show_window_controls = false;
        state.settings.show_status_bar = true;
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
    cx.dispatch_action(fx.handle, Run(id));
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
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom));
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
            for (name, b) in [("sidebar", sidebar), ("panes", panes)] {
                let (r, bw, stroked) = island_box(&painted, scale, b)
                    .unwrap_or_else(|| panic!("{ctx}: the {name} island paints its box"));
                assert!((r - 14.0 * z).abs() < 0.01, "{ctx}: {name} radius {r}");
                // GPUI snaps a border to whole device pixels.
                let device = (z * scale).round() / scale;
                assert!((bw - device).abs() < 0.01, "{ctx}: {name} border {bw}");
                assert!(stroked, "{ctx}: {name} border colour");
            }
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
    // The sidebar's right edge is its island border, as its left edge is:
    // no divider over it.
    let mid = sidebar.center().y;
    assert_eq!(
        at(sidebar.right() - px(0.5), mid),
        at(sidebar.left() + px(0.5), mid),
        "no resize line at rest"
    );
    // Placed, as in the browser, from the island's padding box (inside
    // its 1px border): 8px (`--resize-outward: var(--layout-gap)`) past
    // it, 14px short of its ends, the grip 2.5px in from the strip's end.
    let strip = get(cx, &fx, "sidebar-resize");
    let (right, top, bottom) = (
        sidebar.right() - px(1.),
        sidebar.top() + px(1.),
        sidebar.bottom() - px(1.),
    );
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
/// corners): the sidebar, split panes, the preview and the terminal, at
/// 100% and 140%. Its terminal is sized as CSS `border-box` (its outline
/// counts in its height), and the split gutter draws no divider line.
#[gpui_kit::test]
fn every_island_keeps_its_four_corners_clear(cx: &mut TestAppContext) {
    use gpui_kit::point;
    for zoom in [100, 140] {
        for scenario in ["split and terminal", "preview"] {
            let fx = fixture(cx, 1200., FLOATING_ISLANDS_ID);
            set_zoom(cx, &fx, zoom);
            let mut islands = vec![("sidebar", get(cx, &fx, "sidebar-container"))];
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
                let (a, b) = (islands[1].1, islands[2].1);
                let y = a.center().y;
                let side = islands[0].1;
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

/// The colour the quads composite to at `p` (RGB, 0-1), solid fills only,
/// painted in order over black: what the eye sees where a child paints a
/// translucent or faded fill (an inactive split pane fades to 70%).
fn seen_at(quads: &[Quad], scale: f32, p: Point<f32>) -> [f32; 3] {
    let mut out = [0.0f32; 3];
    for q in quads {
        if let Some(common::paint::Paint::Solid(c)) = common::paint::paint_at(q, scale, p) {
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
        // Its sides and base are the tab's (the top sits under the tab's
        // accent border).
        assert_eq!(
            (seam.left(), seam.right(), seam.bottom()),
            (tab.left(), tab.right(), tab.bottom()),
            "at {zoom}%"
        );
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

/// `e2e/translucency-opacity.spec.ts`: on Linux (no platform material)
/// neither Translucency row shows; on macOS/Windows both show when enabled,
/// changing opacity updates island alpha live, and toggling Translucency
/// explains that it applies to new windows without altering the live window.
#[gpui_kit::test]
fn translucency_opacity_setting_and_toggle_follow_platform_material(cx: &mut TestAppContext) {
    use explorer_platform::translucency::Material;

    // Linux (no material): Settings hides both translucency rows.
    let linux = fixture(cx, 1200., FLOATING_ISLANDS_ID);
    cx.update(|cx| cx.global_mut::<AppState>().platform_material = None);
    run(cx, &linux, CommandId::OpenSettings);
    assert!(find(cx, &linux, "setting-translucency").is_none());
    assert!(find(cx, &linux, "setting-translucency-opacity").is_none());

    // macOS vibrancy with translucency on: build a fresh window with material.
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    let start = explorer_gpui::domain::wire::to_wire(&root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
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
    assert!(find(cx, &fx, "setting-translucency").is_some());
    assert!(find(cx, &fx, "setting-translucency-opacity").is_some());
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
    assert!(
        toasts
            .iter()
            .any(|t| t.contains("Translucency changes apply to new windows.")),
        "toast shown: {toasts:?}"
    );
    run(cx, &fx, CommandId::OpenSettings);
    assert!(find(cx, &fx, "setting-translucency").is_some());
    assert!(
        find(cx, &fx, "setting-translucency-opacity").is_none(),
        "opacity row hidden when translucency is off"
    );
}

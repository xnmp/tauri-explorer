//! The window's chrome against the WebView's (#2022, parity report
//! 2026-12-07): when the title row shows, the tab strip's base line, the
//! flush file list and the rules around it (sidebar edge, navigation bar,
//! status bar), the full-width terminal and the sidebar's resize handle.
//! Colours are read from the painted quads (`common::paint`), so these test
//! what is on screen rather than which elements exist.
#![cfg(not(target_os = "macos"))]

use crate::common;

use std::fs;
use std::rc::Rc;
use std::time::Duration;

use common::paint::{
    band_paints as paints_in, f32_bounds, paint_at, painted_quads, pixels, same, Paint,
};
use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::theme::ThemeTokens;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::theme::Tokens;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::InputEvent as _;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Hsla, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Quad, SharedString,
    TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

/// A `width` x 720 window over a folder of a few files and folders, with
/// `settings` applied before it opens.
fn fixture(
    cx: &mut TestAppContext,
    width: f32,
    settings: impl FnOnce(&mut explorer_gpui::domain::settings::Settings),
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    for d in ["Documents", "Pictures"] {
        fs::create_dir_all(root.join(d)).unwrap();
    }
    for f in ["notes.md", "report.pdf", "totals.py"] {
        fs::write(root.join(f), "x").unwrap();
    }
    let start = explorer_gpui::domain::wire::to_wire(&root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.settings.new_tab_home = false;
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        settings(&mut state.settings);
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

/// Quick Open's walk runs on a worker thread, off the test clock: wait for
/// its final snapshot, not for a pause, or a loaded machine asserts on a
/// partial index.
fn await_quick_open(cx: &mut TestAppContext, fx: &Fixture) {
    settle(cx, fx);
    for _ in 0..4000 {
        let searching = cx.read_entity(&fx.ws, |ws, cx| {
            ws.picker().is_some_and(|p| p.read(cx).searching)
        });
        if !searching {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
        settle(cx, fx);
    }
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

fn tokens(cx: &mut TestAppContext) -> ThemeTokens {
    cx.read(|cx| Tokens::get(cx).t)
}

fn c(rgba: explorer_gpui::domain::theme::Rgba) -> Hsla {
    hsla_of(rgba)
}

fn hsla_of(rgba: explorer_gpui::domain::theme::Rgba) -> Hsla {
    gpui_kit::Rgba {
        r: rgba.0 as f32 / 255.0,
        g: rgba.1 as f32 / 255.0,
        b: rgba.2 as f32 / 255.0,
        a: rgba.3 as f32 / 255.0,
    }
    .into()
}

/// Every quad paint at `p`, topmost first.
fn paints_at(quads: &[Quad], scale: f32, p: Point<f32>) -> Vec<Paint> {
    quads
        .iter()
        .rev()
        .filter_map(|q| paint_at(q, scale, p))
        .collect()
}

fn top(cx: &mut TestAppContext, fx: &Fixture, p: Point<f32>) -> Vec<Paint> {
    let (quads, scale) = painted_quads(cx, fx.handle);
    paints_at(&quads, scale, p)
}

fn is(paint: Option<&Paint>, colour: Hsla) -> bool {
    matches!(paint, Some(Paint::Solid(c)) if same(*c, colour))
}

fn describe(paints: &[Paint]) -> String {
    paints
        .iter()
        .take(3)
        .map(|p| match p {
            Paint::Solid(c) => format!("{:?}", c.to_rgb()),
            Paint::Gradient => "gradient".into(),
        })
        .collect::<Vec<_>>()
        .join(" over ")
}

fn input(cx: &mut TestAppContext, fx: &Fixture, event: gpui_kit::PlatformInput) {
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(event, cx);
    })
    .unwrap();
    settle(cx, fx);
}

fn mouse_move(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>, held: bool) {
    input(
        cx,
        fx,
        MouseMoveEvent {
            position: at,
            pressed_button: held.then_some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }
        .to_platform_input(),
    );
}

/// A left-button drag from `from` to `to` in six moves.
fn drag(cx: &mut TestAppContext, fx: &Fixture, from: Point<Pixels>, to: Point<Pixels>) {
    mouse_move(cx, fx, from, false);
    input(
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
        mouse_move(
            cx,
            fx,
            point(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f),
            true,
        );
    }
    input(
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

fn set_zoom(cx: &mut TestAppContext, fx: &Fixture, zoom: u32) {
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
    settle(cx, fx);
}

fn sidebar_width_setting(cx: &mut TestAppContext) -> f32 {
    cx.read(|cx| AppState::get(cx).settings.sidebar_width)
}

// ── The title row ──────────────────────────────────────────────────────────

/// `titlebar.ts`: with Show Window Controls off, one tab hides the whole
/// row, so the sidebar and panes start at the window's top. A second tab
/// brings it back, without controls. However many panes the one tab has,
/// the row stays hidden (the maintainer's request 2026-12-20; the WebView
/// shows it for a split, renameable, lone tab). With the setting on (the
/// default) the row shows for one tab.
#[gpui_kit::test]
fn the_title_row_shows_only_when_the_strip_has_something_to_show(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1000., |s| s.show_window_controls = false);
    assert!(
        find(cx, &fx, "title-bar").is_none(),
        "one tab, no controls: no title row"
    );
    assert_eq!(get(cx, &fx, "sidebar-container").top(), px(0.));
    assert_eq!(get(cx, &fx, "explorer-pane").top(), px(0.));
    // inside the pane's 1px transparent border (`.explorer-pane`)
    assert_eq!(get(cx, &fx, "nav-bar").top(), px(1.));

    run(cx, &fx, CommandId::NewTab);
    assert!(
        find(cx, &fx, "title-bar").is_some(),
        "two tabs show the strip"
    );
    assert!(
        find(cx, &fx, "window-close").is_none(),
        "the setting is off: no controls"
    );
    run(cx, &fx, CommandId::CloseTab);
    assert!(find(cx, &fx, "title-bar").is_none());

    run(cx, &fx, CommandId::ToggleDualPane);
    assert!(
        find(cx, &fx, "title-bar").is_none(),
        "one tab split in two still hides the row"
    );
    run(cx, &fx, CommandId::SplitDown);
    assert!(
        find(cx, &fx, "title-bar").is_none(),
        "nor does a third pane bring it back"
    );
    run(cx, &fx, CommandId::ClosePane);
    run(cx, &fx, CommandId::ToggleDualPane);
    assert!(find(cx, &fx, "title-bar").is_none());

    run(cx, &fx, CommandId::ToggleWindowControls);
    assert!(
        find(cx, &fx, "title-bar").is_some() && find(cx, &fx, "window-close").is_some(),
        "the controls hold the row open for one tab"
    );
    assert!(cx.read(|cx| AppState::get(cx).settings.show_window_controls));
}

/// `default.css`: the strip ends a pixel above the bar's base, which is the
/// pane's surface with the tab outline (the ink at 10%) running edge to
/// edge, except under the active tab and its feet, which open onto the pane.
#[gpui_kit::test]
fn the_strip_base_line_runs_edge_to_edge_and_opens_under_the_active_tab(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1000., |_| {});
    run(cx, &fx, CommandId::NewTab);
    run(cx, &fx, CommandId::NewTab);
    let t = tokens(cx);
    let pane_rgba = t.card.over(t.background);
    let pane = c(pane_rgba);
    let edge_rgba = t.default_tab_edge();
    let bar = get(cx, &fx, "title-bar");
    let row = get(cx, &fx, "title-row");
    let active = cx.read_entity(&fx.ws, |ws, _| ws.workspace().active_index());
    let tab = find(cx, &fx, ("tab", active)).expect("active tab");
    assert_eq!(
        tab.bottom(),
        bar.bottom() - px(1.),
        "tabs end above the base row"
    );
    // The title bar's own fill is the pane's surface; the seam raster paints
    // the strip shade and the one continuous outline over it.
    let y = f32::from(bar.bottom()) - 0.5;
    let width = f32::from(window_size(cx, &fx).width);
    let lt = cx
        .update_window(fx.handle, |_, w, cx| ui::layout::tokens(w, cx))
        .unwrap();
    let (_, device) = painted_quads(cx, fx.handle);
    let seam = cx.read_entity(&fx.ws, |ws, _| ws.seam(&lt.tab, 1.0, device, row));
    let stroke = explorer_gpui::domain::island_seam::painted_stroke(device);
    let raster = seam.rasterize(device, stroke);
    let py = ((y - f32::from(row.top())) * device).floor() as u32;
    for x in [
        1.5,
        f32::from(get(cx, &fx, "new-tab").center().x),
        width - 1.5,
    ] {
        let px_x = ((x - f32::from(row.left())) * device).floor() as u32;
        assert_eq!(raster.at(px_x, py), edge_rgba, "the base line at x={x}");
    }
    let tab = f32_bounds(tab);
    for x in [tab.left() - 8., tab.center().x, tab.right() + 8.] {
        let px_x = ((x - f32::from(row.left())) * device).floor() as u32;
        assert_eq!(
            raster.at(px_x, py).3,
            0,
            "the active tab's gap in the seam raster at x={x}"
        );
        let paints = top(cx, &fx, point(x, y));
        // `bar_fill` is `--default-surface` (`t.card`) painted over the window
        // background (`t.background`), which composites to `pane`.
        let mut seen = [0.0f32; 3];
        for p in paints.iter().rev() {
            if let Paint::Solid(col) = p {
                let rgb = col.to_rgb();
                for (dst, src) in seen.iter_mut().zip([rgb.r, rgb.g, rgb.b]) {
                    *dst = src * rgb.a + *dst * (1.0 - rgb.a);
                }
            }
        }
        let seen = Hsla::from(gpui_kit::Rgba {
            r: seen[0],
            g: seen[1],
            b: seen[2],
            a: 1.0,
        });
        assert!(
            same(seen, pane),
            "the active tab's gap shows the pane at x={x}: {seen:?} vs {pane:?} ({})",
            describe(&paints)
        );
    }
}

// ── The file list and the rules around it ──────────────────────────────────

/// `default.css`, `ExplorerPane.svelte`, `NavigationBar.svelte`,
/// `StatusBar.svelte`: the file pane is flush, square and one surface with
/// the sidebar; a 1px rule inside the sidebar's edge (the ink at 18%, under
/// the resize handle's divider) keeps them apart; the navigation bar has a
/// divider under it on the pane's surface, and the Details header starts
/// right below it; the status bar has a divider above it and no border of
/// its own. The parity capture showed a 6px gutter, a 1px border and
/// rounded corners round the list, and a pane-coloured line across the
/// header.
#[gpui_kit::test]
fn the_file_list_is_flush_with_the_sidebar_and_ruled_like_the_webview(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |s| s.view_mode = "details".into());
    for zoom in [100, 140] {
        set_zoom(cx, &fx, zoom);
        let ctx = format!("zoom {zoom}");
        let t = tokens(cx);
        let pane = c(t.card.over(t.background));
        let win = window_size(cx, &fx);
        let sidebar = get(cx, &fx, "sidebar-container");
        let frame = find(cx, &fx, "pane-frame-1").expect("pane frame");
        // `.explorer-pane`: its 1px transparent border frames the bar and
        // the list, the pane's surface showing through it.
        let pane_box = get(cx, &fx, "explorer-pane");
        let nav = get(cx, &fx, "nav-bar");
        let status = get(cx, &fx, "status-bar");
        let header = get(cx, &fx, "details-header");

        assert_eq!(
            pane_box.left(),
            sidebar.right(),
            "{ctx}: no gap after the sidebar"
        );
        assert_eq!(pane_box.right(), win.width, "{ctx}: to the window's edge");
        assert_eq!(
            pane_box.bottom(),
            status.top(),
            "{ctx}: down to the status bar"
        );
        assert_eq!(
            nav.left(),
            pane_box.left() + px(1.),
            "{ctx}: the bar spans the pane"
        );
        assert_eq!(nav.right(), frame.right(), "{ctx}: as the list does");
        assert_eq!(frame.top(), nav.bottom(), "{ctx}: the pane follows the bar");
        assert_eq!(
            header.top(),
            nav.bottom(),
            "{ctx}: the header follows the bar"
        );

        // The sidebar's edge: the handle's divider over the 18% rule, in the
        // colour the layout resolved (`sidebar_edge` over an opaque body; the
        // ink itself over a translucent window material, as on Windows).
        let mid = f32::from(sidebar.center().y);
        let edge_x = f32::from(sidebar.right()) - 0.5;
        let paints = top(cx, &fx, point(edge_x, mid));
        let rule = cx
            .update_window(fx.handle, |_, w, cx| {
                ui::layout::tokens(w, cx)
                    .sidebar_rule
                    .expect("default rules the sidebar")
                    .color
            })
            .unwrap();
        assert!(
            is(paints.first(), c(t.divider)) && is(paints.get(1), c(rule)),
            "{ctx}: sidebar edge {}",
            describe(&paints)
        );
        let inside = top(cx, &fx, point(edge_x - 1.0, mid));
        assert!(
            is(inside.first(), pane),
            "{ctx}: one surface {}",
            describe(&inside)
        );
        // Below the rows, the list is the pane's surface right from the
        // sidebar's edge to the window's.
        let y = f32::from(status.top()) - 4.0;
        for x in [f32::from(sidebar.right()) + 0.5, f32::from(win.width) - 0.5] {
            let paints = top(cx, &fx, point(x, y));
            assert!(
                is(paints.first(), pane),
                "{ctx}: flush pane at x={x}: {}",
                describe(&paints)
            );
        }

        // The navigation bar's rule, on the pane's surface.
        let x = f32::from(nav.center().x);
        let paints = top(cx, &fx, point(x, f32::from(nav.bottom()) - 0.5));
        // (the layout's toolbar rule, drawn over the bar's card fill)
        assert!(
            is(paints.first(), c(t.divider)) && is(paints.get(1), c(t.card.over(t.background))),
            "{ctx}: nav rule {}",
            describe(&paints)
        );
        // The header is one colour from its top to its rule.
        let header_f = f32_bounds(header);
        for p in pixels(Bounds::new(
            point(x, header_f.top()),
            size(1.0, header_f.size.height - 1.0),
        )) {
            let paints = top(cx, &fx, p);
            assert!(
                is(paints.first(), c(t.background)),
                "{ctx}: header at y={}: {}",
                p.y,
                describe(&paints)
            );
        }
        // The status bar: a divider above it, its own fill below.
        let s = f32::from(status.top());
        let above = top(cx, &fx, point(x, s - 0.5));
        assert!(
            is(above.first(), c(t.divider)) && is(above.get(1), pane),
            "{ctx}: status rule {}",
            describe(&above)
        );
        let below = top(cx, &fx, point(x, s + 0.5));
        assert!(
            // its translucent fill over the window body, as the browser
            // paints it
            is(below.first(), c(t.card_secondary)),
            "{ctx}: status bar has no border of its own {}",
            describe(&below)
        );
    }
}

/// `+page.svelte`: the terminal is a sibling of `.main-content`, so it runs
/// the window's full width under the sidebar, which ends above it.
#[gpui_kit::test]
fn the_terminal_spans_the_window_under_the_sidebar(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1000., |_| {});
    run(cx, &fx, CommandId::ToggleTerminal);
    let terminal = get(cx, &fx, "terminal-panel");
    let sidebar = get(cx, &fx, "sidebar-container");
    let status = get(cx, &fx, "status-bar");
    assert_eq!(terminal.left(), px(0.));
    assert_eq!(terminal.size.width, window_size(cx, &fx).width);
    assert_eq!(
        sidebar.bottom(),
        terminal.top(),
        "the sidebar ends above it"
    );
    assert_eq!(terminal.bottom(), status.top());
    run(cx, &fx, CommandId::ToggleTerminal);
}

// ── The sidebar's resize handle ─────────────────────────────────────────────

/// `ResizeHandle.svelte`: a 10px strip reaching 3px past the sidebar's
/// edge. A drag follows the pointer in design pixels and saves its width
/// once it ends; the bounds are 180..400 (`panel-resize-contract.spec.ts`).
#[gpui_kit::test]
fn dragging_the_sidebar_edge_resizes_it_and_saves_the_width(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |_| {});
    for zoom in [100u32, 150] {
        set_zoom(cx, &fx, zoom);
        cx.update(|cx| AppState::update_settings(cx, |s| s.sidebar_width = 240.0));
        settle(cx, &fx);
        let scale = zoom as f32 / 100.0;
        let sidebar = get(cx, &fx, "sidebar-container");
        assert_eq!(f32::from(sidebar.size.width), 240.0 * scale, "zoom {zoom}");
        let handle = get(cx, &fx, "sidebar-resize");
        assert!(
            (f32::from(handle.right() - sidebar.right()) - 3.0 * scale).abs() <= 0.5
                && (f32::from(handle.size.width) - 10.0 * scale).abs() <= 0.5,
            "zoom {zoom}: {handle:?} vs {sidebar:?}"
        );
        let from = handle.center();
        drag(cx, &fx, from, point(from.x + px(60.), from.y));
        let after = get(cx, &fx, "sidebar-container");
        assert!(
            (f32::from(after.size.width - sidebar.size.width) - 60.0).abs() < 0.5,
            "zoom {zoom}: follows the pointer ({sidebar:?} -> {after:?})"
        );
        assert!(
            (sidebar_width_setting(cx) - (240.0 + 60.0 / scale)).abs() < 0.5,
            "zoom {zoom}: saved in design pixels: {}",
            sidebar_width_setting(cx)
        );
        // Far past the greatest width it stops there. Under the least one it
        // changes style (`sidebar_drag`, #2446).
        let from = get(cx, &fx, "sidebar-resize").center();
        drag(cx, &fx, from, point(from.x + px(1100.), from.y));
        assert_eq!(sidebar_width_setting(cx), 400.0);
    }
}

// ── Split pane dividers ────────────────────────────────────────────────────

/// The x of the divider between split panes `a` and `b` (the gap's middle).
fn divider_between(
    cx: &mut TestAppContext,
    fx: &Fixture,
    a: &'static str,
    b: &'static str,
) -> Point<Pixels> {
    let (a, b) = (get(cx, fx, a), get(cx, fx, b));
    point((a.right() + b.left()) / 2.0, a.center().y)
}

/// The active tab's top split ratio, as the session saves it.
fn saved_ratio(cx: &mut TestAppContext, fx: &Fixture) -> f32 {
    cx.read_entity(&fx.ws, |ws, cx| {
        let saved = ws.capture_window(cx);
        match &saved.tabs[saved.active_tab].layout {
            explorer_gpui::domain::window_session::SavedNode::Split { ratio, .. } => *ratio,
            other => panic!("not a split: {other:?}"),
        }
    })
}

/// A press and moves with the button held, not released.
fn press_and_move(cx: &mut TestAppContext, fx: &Fixture, from: Point<Pixels>, to: Point<Pixels>) {
    mouse_move(cx, fx, from, false);
    input(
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
        mouse_move(cx, fx, from + (to - from) * f, true);
    }
}

fn release(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>) {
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

/// `pane-resize-lifetime.spec.ts`: dragging a split's divider resizes both
/// panes and commits the ratio to the tab, which the session saves; it
/// is that tab's alone, so another tab's split keeps its own.
#[gpui_kit::test]
fn dragging_a_split_divider_resizes_the_panes_and_saves_the_ratio(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1400., |_| {});
    run(cx, &fx, CommandId::SplitRight);
    let (a, b) = (get(cx, &fx, "pane-frame-1"), get(cx, &fx, "pane-frame-2"));
    assert!((saved_ratio(cx, &fx) - 0.5).abs() < 1e-6);
    let from = divider_between(cx, &fx, "pane-frame-1", "pane-frame-2");
    drag(cx, &fx, from, point(from.x + px(140.), from.y));
    let (a2, b2) = (get(cx, &fx, "pane-frame-1"), get(cx, &fx, "pane-frame-2"));
    assert!(a2.size.width > a.size.width + px(100.), "{a:?} -> {a2:?}");
    assert!(b2.size.width < b.size.width - px(100.), "{b:?} -> {b2:?}");
    let committed = saved_ratio(cx, &fx);
    assert!(committed > 0.6, "saved {committed}");
    // Later hovering is inert: the gesture ended with the release.
    mouse_move(cx, &fx, point(from.x - px(200.), from.y), false);
    settle(cx, &fx);
    assert_eq!(saved_ratio(cx, &fx), committed);
    // A second tab's split starts at its own even ratio.
    run(cx, &fx, CommandId::NewTab);
    run(cx, &fx, CommandId::SplitRight);
    assert!((saved_ratio(cx, &fx) - 0.5).abs() < 1e-6);
    let (c, d) = (get(cx, &fx, "pane-frame-3"), get(cx, &fx, "pane-frame-4"));
    assert!(
        (f32::from(c.size.width) - f32::from(d.size.width)).abs() < 2.0,
        "the new tab's panes are even: {c:?} {d:?}"
    );
    run(cx, &fx, CommandId::PrevTab);
    assert_eq!(saved_ratio(cx, &fx), committed);
    let a3 = get(cx, &fx, "pane-frame-1");
    assert!((f32::from(a3.size.width) - f32::from(a2.size.width)).abs() < 1.0);
}

/// #2694: where panels stand apart, the gap between two is what resizes them:
/// all of it, at any zoom, with nothing drawn in it until the pointer rests
/// there, and then a small grip in its middle.
#[gpui_kit::test]
fn the_whole_gap_between_two_panels_resizes_them(cx: &mut TestAppContext) {
    use explorer_gpui::domain::layout::{FLOATING_ISLANDS_ID, FRAME_ID};
    for (layout, zoom) in [(FRAME_ID, 100), (FRAME_ID, 140), (FLOATING_ISLANDS_ID, 140)] {
        let fx = fixture(cx, 1800., |s| s.layout_theme = layout.into());
        set_zoom(cx, &fx, zoom);
        run(cx, &fx, CommandId::SplitRight);
        run(cx, &fx, CommandId::TogglePreviewPane);
        run(cx, &fx, CommandId::ToggleTerminal);
        let scale = zoom as f32 / 100.;
        for (first, second, across) in [
            ("sidebar-container", "pane-frame-1", true),
            ("pane-frame-1", "pane-frame-2", true),
            ("pane-frame-2", "preview-dock", true),
            ("pane-frame-1", "terminal-island", false),
            ("preview-dock", "pane-column", false),
        ] {
            if first == "preview-dock" {
                run(cx, &fx, CommandId::ToggleTerminal);
                run(cx, &fx, CommandId::PreviewPanePositionTop);
            }
            let what = format!("{layout} at {zoom}%, {first} and {second}");
            let gap = |cx: &mut TestAppContext| {
                let (a, b) = (get(cx, &fx, first), get(cx, &fx, second));
                match across {
                    true => (f32::from(a.right()), f32::from(b.left())),
                    false => (f32::from(a.bottom()), f32::from(b.top())),
                }
            };
            let (from, to) = gap(cx);
            assert!(to - from > 5. * scale, "{what}: {from}..{to}");
            let level = get(cx, &fx, "pane-frame-1").center();
            let at = |v: f32| match across {
                true => point(px(v), level.y),
                false => point(level.x, px(v)),
            };
            let marks = |cx: &mut TestAppContext| {
                let t = tokens(cx);
                let (painted, device) = painted_quads(cx, fx.handle);
                let along = |q: &Quad| {
                    let b = common::paint::f32_bounds_scaled(q.bounds, device);
                    match across {
                        true => (b.left(), b.right(), b.size.height),
                        false => (b.top(), b.bottom(), b.size.width),
                    }
                };
                let hot = [c(t.text_tertiary), c(t.accent)];
                (painted.iter())
                    .filter(|q| {
                        let middle = common::paint::f32_bounds_scaled(q.bounds, device).center();
                        let shown = common::paint::top_paint(&painted, device, middle);
                        let paint = paint_at(q, device, middle).filter(|p| Some(*p) == shown);
                        hot.iter().any(|c| is(paint.as_ref(), *c))
                    })
                    .map(along)
                    // A focused pane's own accent edge is not in the gap.
                    .filter(|(a, b, _)| *a > from && *b < to)
                    .collect::<Vec<_>>()
            };
            mouse_move(cx, &fx, point(px(1.), px(1.)), false);
            settle(cx, &fx);
            assert_eq!(marks(cx), [], "{what}: nothing at rest");
            mouse_move(cx, &fx, at((from + to) / 2.), false);
            cx.executor().advance_clock(Duration::from_millis(300));
            settle(cx, &fx);
            let [(a, b, len)] = marks(cx)[..] else {
                panic!("{what}: one grip under the pointer: {:?}", marks(cx));
            };
            let off = (a + b) / 2. - (from + to) / 2.;
            assert!(off.abs() <= 1.5, "{what}: {off}px off the gap's middle");
            assert!(len <= 50. * scale, "{what}: a grip, not a line: {len}");
            for end in [from + 1.5, to - 1.5] {
                let (before, _) = gap(cx);
                press_and_move(cx, &fx, at(end), at(end - 30.));
                release(cx, &fx, at(end - 30.));
                settle(cx, &fx);
                let (after, _) = gap(cx);
                assert!(
                    (before - after - 30.).abs() < 2.,
                    "{what}: grabbed at {end} of {from}..{to}: {before} -> {after}"
                );
                press_and_move(cx, &fx, at(end - 30.), at(end));
                release(cx, &fx, at(end));
                settle(cx, &fx);
            }
        }
    }
}

/// Where panels touch, the terminal's strip lies over the files, and a press
/// on it is the strip's alone: the files' would clear the selection (#2694).
#[gpui_kit::test]
fn the_terminals_strip_keeps_a_press_from_the_files_under_it(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |s| s.show_status_bar = false);
    run(cx, &fx, CommandId::ToggleTerminal);
    run(cx, &fx, CommandId::SelectAll);
    let all = selected(cx, &fx);
    assert!(all.len() > 1, "{all:?}");
    let height = |cx: &mut TestAppContext| get(cx, &fx, "terminal-island").size.height;
    let at = get(cx, &fx, "terminal-island").origin + point(px(500.), px(-2.));
    let before = height(cx);
    drag(cx, &fx, at, at - point(px(0.), px(40.)));
    assert_eq!(height(cx), before + px(40.));
    assert_eq!(selected(cx, &fx), all, "the files never saw the press");
}

/// AUD-7b (`ExplorerPane.svelte:481-506`): a split pane taking the focus
/// fades from the inactive pane's 0.7 opacity to whole over 80ms
/// (`--transition-fast`), from where it stood; the pane it leaves fades
/// down the same way.
#[gpui_kit::test]
fn a_split_pane_lights_up_over_the_fast_transition(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |s| s.dim_unfocused_panes = true);
    run(cx, &fx, CommandId::SplitRight);
    cx.update(|cx| cx.set_reduce_motion(false));
    let fills = |cx: &mut TestAppContext, ms: u64| {
        pane_fills(cx, &fx, ms).map(|f| f.expect("both panes drawn"))
    };
    let [inactive, active] = fills(cx, 0);
    assert!(
        (inactive / active - 0.7).abs() < 0.01,
        "{inactive} {active}"
    );
    run(cx, &fx, CommandId::FocusNextPane);
    let start = fills(cx, 0);
    let [rising, falling] = fills(cx, 40);
    let end = fills(cx, 200);
    assert_eq!(start, [inactive, active], "it starts where it stood");
    assert!(
        rising > inactive && rising < active,
        "pane 1 fading up: {rising}"
    );
    assert!(
        falling > inactive && falling < active,
        "pane 2 fading down: {falling}"
    );
    assert_eq!(end, [active, inactive], "settled");
}

/// #2480: the panes of a split are drawn alike until "Dim Unfocused Panes"
/// is on; its palette command switches it either way at once.
#[gpui_kit::test]
fn unfocused_panes_dim_only_when_the_setting_asks(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |_| {});
    run(cx, &fx, CommandId::SplitRight);
    let ratio = |cx: &mut TestAppContext| {
        let [unfocused, focused] = pane_fills(cx, &fx, 200).map(|f| f.expect("both panes drawn"));
        unfocused / focused
    };
    assert_eq!(ratio(cx), 1.0, "off by default");
    cx.update_window(fx.handle, |_, w, cx| w.hover("pane-frame-1", cx))
        .unwrap();
    settle(cx, &fx);
    assert_eq!(ratio(cx), 1.0, "nor does the pointer change it");
    cx.update_window(fx.handle, |_, w, cx| w.hover("pane-frame-2", cx))
        .unwrap();
    settle(cx, &fx);
    run(cx, &fx, CommandId::ToggleDimUnfocusedPanes);
    assert!((ratio(cx) - 0.7).abs() < 0.01, "on");
    run(cx, &fx, CommandId::ToggleDimUnfocusedPanes);
    assert_eq!(ratio(cx), 1.0, "off again");
}

/// The painted alpha of each pane frame's own fill (panes 1 and 2), `ms`
/// later: `None` for a frame not drawn (a split's new pane on its first
/// frame, still under the held source frame, RN-11).
fn pane_fills(cx: &mut TestAppContext, fx: &Fixture, ms: u64) -> [Option<f32>; 2] {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(ms));
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        let scale = w.scale_factor();
        let quads = w.painted_quads();
        ["pane-frame-1", "pane-frame-2"].map(|id| {
            let own = w.find(id).bounds();
            quads
                .iter()
                .find(|q| {
                    (q.bounds.origin.x.0 / scale - f32::from(own.origin.x)).abs() < 0.5
                        && (q.bounds.origin.y.0 / scale - f32::from(own.origin.y)).abs() < 0.5
                        && (q.bounds.size.width.0 / scale - f32::from(own.size.width)).abs() < 0.5
                })
                .and_then(|q| q.background.as_solid())
                .map(|c| c.a)
        })
    })
    .unwrap()
}

/// AUD-7c: the pane a split frames was the lit lone pane, so its new
/// frame starts lit and dims over `--transition-fast` as the new pane
/// takes over (`.explorer-pane.inactive`'s transition), instead of
/// snapping to inactive on its first frame.
#[gpui_kit::test]
fn splitting_dims_the_source_pane_over_the_fast_transition(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |s| s.dim_unfocused_panes = true);
    cx.update(|cx| cx.set_reduce_motion(false));
    cx.dispatch_action(fx.handle, Run::keys(CommandId::SplitRight));
    let [source, _] = pane_fills(cx, &fx, 0);
    let [dimming, _] = pane_fills(cx, &fx, 40);
    let [settled, lit] = pane_fills(cx, &fx, 200);
    let (source, dimming, settled, lit) = (
        source.expect("the source's fill"),
        dimming.expect("the source's fill"),
        settled.expect("the source's fill"),
        lit.expect("the new pane's fill once uncovered"),
    );
    assert!(
        (source - lit).abs() < 0.01,
        "the source starts lit: {source} {lit}"
    );
    assert!(
        dimming < lit && dimming > lit * 0.7 + 0.001,
        "dimming: {dimming} of {lit}"
    );
    assert!(
        (settled / lit - 0.7).abs() < 0.01,
        "settled inactive: {settled} {lit}"
    );
}

/// Leaving the window mid-drag drops the drag: the ratio stays where it
/// was and the release commits nothing (`window blur cancels a queued
/// resize`).
#[gpui_kit::test]
fn leaving_the_window_cancels_a_divider_drag(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1400., |_| {});
    run(cx, &fx, CommandId::SplitRight);
    let before = get(cx, &fx, "pane-frame-1");
    let from = divider_between(cx, &fx, "pane-frame-1", "pane-frame-2");
    let to = point(from.x + px(200.), from.y);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    settle(cx, &fx);
    press_and_move(cx, &fx, from, to);
    gpui_kit::VisualTestContext::from_window(fx.handle, cx).deactivate_window();
    settle(cx, &fx);
    release(cx, &fx, to);
    settle(cx, &fx);
    assert!(
        (saved_ratio(cx, &fx) - 0.5).abs() < 1e-6,
        "{}",
        saved_ratio(cx, &fx)
    );
    let after = get(cx, &fx, "pane-frame-1");
    assert!(
        (f32::from(after.size.width) - f32::from(before.size.width)).abs() < 1.0,
        "{before:?} -> {after:?}"
    );
}

/// Switching tabs mid-drag drops the drag without changing either tab
/// (`tab switch cancels a pending resize`).
#[gpui_kit::test]
fn switching_tabs_cancels_a_divider_drag(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1400., |_| {});
    run(cx, &fx, CommandId::NewTab);
    run(cx, &fx, CommandId::PrevTab);
    run(cx, &fx, CommandId::SplitRight);
    let from = divider_between(cx, &fx, "pane-frame-1", "pane-frame-3");
    let to = point(from.x + px(200.), from.y);
    press_and_move(cx, &fx, from, to);
    cx.dispatch_action(fx.handle, Run::keys(CommandId::NextTab));
    settle(cx, &fx);
    release(cx, &fx, to);
    settle(cx, &fx);
    assert!(
        find(cx, &fx, "pane-frame-3").is_none(),
        "the other tab shows"
    );
    run(cx, &fx, CommandId::PrevTab);
    assert!(
        (saved_ratio(cx, &fx) - 0.5).abs() < 1e-6,
        "{}",
        saved_ratio(cx, &fx)
    );
}

/// Each split pane's bar hides its own buttons when it is narrow
/// (`@container (max-width: 400px)` per `NavigationBar`, polish #35).
#[gpui_kit::test]
fn a_narrow_split_pane_hides_only_its_own_navigation_buttons(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1400., |_| {});
    run(cx, &fx, CommandId::SplitRight);
    let controls = |cx: &mut TestAppContext, frame: &'static str| {
        cx.update_window(fx.handle, |_, w, _| {
            w.within(SharedString::from(frame))
                .try_find("nav-controls")
                .is_some()
        })
        .unwrap()
    };
    assert!(controls(cx, "pane-frame-1") && controls(cx, "pane-frame-2"));
    let from = divider_between(cx, &fx, "pane-frame-1", "pane-frame-2");
    let right = get(cx, &fx, "pane-frame-2").right();
    drag(cx, &fx, from, point(right - px(250.), from.y));
    assert!(
        controls(cx, "pane-frame-1"),
        "the wide pane keeps its buttons"
    );
    assert!(
        !controls(cx, "pane-frame-2"),
        "the narrow pane drops its own"
    );
}

/// A press on the part of the handle that reaches over the file list
/// resizes the sidebar; it does not start a marquee in the list.
#[gpui_kit::test]
fn the_handle_owns_the_strip_it_reaches_over_the_list(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |_| {});
    let sidebar = get(cx, &fx, "sidebar-container");
    let at = point(sidebar.right() + px(2.), sidebar.center().y);
    drag(cx, &fx, at, point(at.x + px(30.), at.y));
    assert!((sidebar_width_setting(cx) - 270.0).abs() < 0.5);
}

/// Tab steps until the sidebar's handle holds the keyboard.
fn tab_to_sidebar_handle(cx: &mut TestAppContext, fx: &Fixture) {
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    let handle = fx.ws.read_with(cx, |ws, _| ws.sidebar_handle().clone());
    for _ in 0..40 {
        cx.simulate_keystrokes(fx.handle, "tab");
        settle(cx, fx);
        if cx
            .update_window(fx.handle, |_, w, _| handle.is_focused(w))
            .unwrap()
        {
            return;
        }
    }
    panic!("Tab never reached the sidebar's handle");
}

/// The separator is a Tab stop (`ResizeHandle.svelte`, `tabindex="0"`)
/// that takes the keyboard once Tab reaches it: arrows step 10px, Home and
/// End jump to the bounds, and the file selection stays put (NV2-PR1-1).
#[gpui_kit::test]
fn the_sidebar_handle_resizes_from_the_keyboard(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |_| {});
    let selected = || {
        |ws: &WorkspaceView, cx: &gpui_kit::App| ws.active_pane().read(cx).state.selected_entries()
    };
    let before = cx.read_entity(&fx.ws, selected());
    tab_to_sidebar_handle(cx, &fx);
    let press = |cx: &mut TestAppContext, key: &str| {
        cx.update_window(fx.handle, |_, w, cx| w.press(key, cx))
            .unwrap();
        settle(cx, &fx);
    };
    press(cx, "right");
    assert_eq!(sidebar_width_setting(cx), 250.0);
    press(cx, "left");
    press(cx, "left");
    assert_eq!(sidebar_width_setting(cx), 230.0);
    press(cx, "home");
    assert_eq!(sidebar_width_setting(cx), 180.0);
    press(cx, "end");
    assert_eq!(sidebar_width_setting(cx), 400.0);
    assert_eq!(
        cx.read_entity(&fx.ws, selected()),
        before,
        "the keys moved the handle, not the file selection"
    );
}

/// NV2-PR1-1: a press on the handle leaves the keyboard where it was
/// (`startResize` prevents the pointerdown's default, so the browser does
/// not focus the separator): after a click on it, the arrows still move
/// the file selection and the sidebar keeps its width.
#[gpui_kit::test]
fn a_press_on_the_sidebar_handle_leaves_the_keyboard_on_the_list(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |_| {});
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    cx.simulate_keystrokes(fx.handle, "down");
    settle(cx, &fx);
    let first = selected(cx, &fx);
    assert_eq!(first.len(), 1, "the list has the keys: {first:?}");
    cx.update_window(fx.handle, |_, w, cx| w.click("sidebar-resize", cx))
        .unwrap();
    settle(cx, &fx);
    let handle = fx.ws.read_with(cx, |ws, _| ws.sidebar_handle().clone());
    assert!(
        !cx.update_window(fx.handle, |_, w, _| handle.is_focused(w))
            .unwrap(),
        "the press does not focus the handle"
    );
    cx.simulate_keystrokes(fx.handle, "down");
    settle(cx, &fx);
    assert_ne!(selected(cx, &fx), first, "Down still moves the selection");
    assert_eq!(
        sidebar_width_setting(cx),
        240.0,
        "the sidebar kept its width"
    );
}

/// PS-31: under keyboard focus the handle draws `:focus-visible`'s ring at
/// once (a 2px `--focus-stroke-outer` outline inset by its width, on the
/// handle's box) and grows its accent bar after the same 250ms delay as
/// hover (`transition-delay` on `:is(:hover, :focus-visible)`); a pointer
/// press elsewhere ends the ring.
#[gpui_kit::test]
fn the_keyboard_focused_sidebar_handle_draws_its_ring_and_bar(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |_| {});
    assert!(find(cx, &fx, "sidebar-resize-ring").is_none());
    tab_to_sidebar_handle(cx, &fx);
    let strip = get(cx, &fx, "sidebar-resize");
    let ring = find(cx, &fx, "sidebar-resize-ring").expect("the keyboard ring");
    assert_eq!(ring, strip, "the ring is the handle's own box");
    assert_eq!(
        get(cx, &fx, "sidebar-resize-line").size.width,
        px(1.),
        "the bar waits for the delay"
    );
    cx.executor().advance_clock(Duration::from_millis(300));
    settle(cx, &fx);
    assert_eq!(
        get(cx, &fx, "sidebar-resize-line").size.width,
        px(3.),
        "then grows"
    );
    cx.update_window(fx.handle, |_, w, cx| w.click("sidebar-resize", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(
        find(cx, &fx, "sidebar-resize-ring").is_none(),
        "a pointer press ends the keyboard ring"
    );
}

/// At rest the handle draws a 1px divider on the sidebar's last pixel; after
/// 250ms of hover it is a 3px accent bar centred there.
#[gpui_kit::test]
fn the_handle_grows_into_an_accent_bar_after_the_hover_delay(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |_| {});
    let t = tokens(cx);
    let sidebar = get(cx, &fx, "sidebar-container");
    let line = get(cx, &fx, "sidebar-resize-line");
    assert_eq!(line.size.width, px(1.));
    assert_eq!(line.right(), sidebar.right());
    let at = get(cx, &fx, "sidebar-resize").center();
    mouse_move(cx, &fx, at, false);
    assert_eq!(
        get(cx, &fx, "sidebar-resize-line").size.width,
        px(1.),
        "not before the delay"
    );
    cx.executor().advance_clock(Duration::from_millis(300));
    settle(cx, &fx);
    let line = get(cx, &fx, "sidebar-resize-line");
    assert_eq!(line.size.width, px(3.));
    assert_eq!(line.center().x, sidebar.right() - px(0.5));
    let paints = top(
        cx,
        &fx,
        point(f32::from(line.center().x), f32::from(line.center().y)),
    );
    assert!(is(paints.first(), c(t.accent)), "{}", describe(&paints));
    // Leaving drops it at once.
    mouse_move(cx, &fx, point(px(600.), px(400.)), false);
    assert_eq!(get(cx, &fx, "sidebar-resize-line").size.width, px(1.));
}

/// The chrome's layout invariants across window widths, zooms, the preview
/// dock and the status bar: the file area starts at the sidebar's edge with
/// no gap and reaches the window's right edge (or the preview dock); the
/// navigation bar sits on top of it; the status bar, when shown, follows it
/// with no gap; nothing is inset or rounded.
#[gpui_kit::test]
fn the_chrome_stays_flush_across_widths_zooms_and_docks(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |_| {});
    for width in [900., 1600.] {
        cx.simulate_window_resize(fx.handle, size(px(width), px(720.)));
        for zoom in [100, 140] {
            for preview in [false, true] {
                for status in [true, false] {
                    cx.update(|cx| {
                        AppState::update_settings(cx, |s| {
                            s.zoom_level = zoom as f64;
                            s.show_preview_pane = preview;
                            s.preview_pane_position = "right".into();
                            s.show_status_bar = status;
                        })
                    });
                    settle(cx, &fx);
                    let ctx = format!("{width}px, zoom {zoom}, preview {preview}, status {status}");
                    let win = window_size(cx, &fx);
                    let sidebar = get(cx, &fx, "sidebar-container");
                    let column = get(cx, &fx, "pane-column");
                    let frame = get(cx, &fx, "explorer-pane");
                    let nav = get(cx, &fx, "nav-bar");
                    assert_eq!(column.left(), sidebar.right(), "{ctx}: no gap");
                    assert_eq!(frame.left(), sidebar.right(), "{ctx}: no inset");
                    assert_eq!(frame.right(), column.right(), "{ctx}: no inset");
                    assert_eq!(frame.top(), column.top(), "{ctx}");
                    assert_eq!(
                        find(cx, &fx, "pane-frame-1").expect("pane frame").top(),
                        nav.bottom(),
                        "{ctx}"
                    );
                    let right = if preview {
                        get(cx, &fx, "preview-dock").left()
                    } else {
                        win.width
                    };
                    assert_eq!(column.right(), right, "{ctx}: to the edge");
                    let bottom = if status {
                        get(cx, &fx, "status-bar").top()
                    } else {
                        assert!(find(cx, &fx, "status-bar").is_none());
                        win.height
                    };
                    assert_eq!(frame.bottom(), bottom, "{ctx}: down to the bottom");
                    assert_eq!(sidebar.bottom(), bottom, "{ctx}: the sidebar too");
                }
            }
        }
    }
}

// ── Selection and the focus ring ────────────────────────────────────────────

fn selected(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    cx.read_entity(&fx.ws, |ws, cx| {
        ws.active_pane()
            .read(cx)
            .state
            .selected_entries()
            .into_iter()
            .map(|(p, _)| explorer_gpui::domain::paths::basename(&p).to_string())
            .collect()
    })
}

fn texts_in(cx: &mut TestAppContext, fx: &Fixture, scope: &'static str) -> Vec<String> {
    let bounds = get(cx, fx, scope);
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible() && bounds.contains(&t.bounds().center()))
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

fn entry_id(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> gpui_kit::SharedString {
    let path = cx.read_entity(&fx.ws, |ws, cx| {
        ws.active_pane()
            .read(cx)
            .state
            .path()
            .trim_end_matches('/')
            .to_string()
    });
    format!("entry-{}", explorer_gpui::domain::paths::join(&path, name)).into()
}

fn row_of(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> Bounds<Pixels> {
    let id = entry_id(cx, fx, name);
    find(cx, fx, id).unwrap_or_else(|| panic!("row {name}"))
}

/// `explorer.svelte.ts`: a folder that just listed selects its first entry
/// ("1 selected" in the status bar). The keyboard focus ring
/// (`FileList.svelte`: 2px `--focus-stroke-outer` at `-2px`) is
/// `:focus-visible`: a fresh window's row has none, the keyboard moving the
/// cursor shows it, a pointer press hides it (`domain::focus_ring`). The
/// selected row's bar is the 3px `--selection-indicator-width` at the zoom.
#[gpui_kit::test]
fn the_first_entry_starts_selected_and_the_ring_follows_the_keyboard(cx: &mut TestAppContext) {
    // The user's settings: Folder Peek off, so the bar is the row's edge.
    let fx = fixture(cx, 1200., |s| {
        s.view_mode = "details".into();
        s.zoom_level = 140.;
        s.folder_peek = false;
    });
    let t = tokens(cx);
    assert_eq!(selected(cx, &fx), ["Documents"]);
    assert!(
        texts_in(cx, &fx, "status-bar").contains(&"1 selected".to_string()),
        "{:?}",
        texts_in(cx, &fx, "status-bar")
    );
    assert!(
        find(cx, &fx, "focus-ring").is_none(),
        "a fresh window's first row is selected without the ring"
    );
    let row = row_of(cx, &fx, "Documents");
    let y = f32::from(row.center().y);
    let fill = top(cx, &fx, point(f32::from(row.left()) + 6.0, y));
    assert!(
        is(fill.first(), c(t.selection())),
        "soft selection fill (#2261): {}",
        describe(&fill)
    );

    // The keyboard moves the cursor: the 1px focus edge + stronger fill, on the new cursor.
    cx.update_window(fx.handle, |_, w, cx| w.press("down", cx))
        .unwrap();
    settle(cx, &fx);
    let cursor = selected(cx, &fx)[0].clone();
    let row = row_of(cx, &fx, &cursor);
    let ring = find(cx, &fx, "focus-ring").expect("ring after a key");
    assert_eq!(ring, row, "the ring covers the row's outer edge");
    let mid = f32::from(row.center().x);
    let paints = top(cx, &fx, point(mid, f32::from(row.top()) + 0.5));
    assert!(
        is(paints.first(), c(t.entry_focus_edge())),
        "1px entry-focus-edge on the top edge (#2261): {}",
        describe(&paints)
    );
    let inside = top(cx, &fx, point(mid, f32::from(row.top()) + 2.5));
    assert!(
        !is(inside.first(), c(t.entry_focus_edge())),
        "not wider than 1px: {}",
        describe(&inside)
    );

    // A pointer press hides the ring; the row keeps its soft fill, with no left bar.
    let notes = entry_id(cx, &fx, "notes.md");
    cx.update_window(fx.handle, |_, w, cx| w.click(notes, cx))
        .unwrap();
    settle(cx, &fx);
    assert_eq!(selected(cx, &fx), ["notes.md"]);
    assert!(
        find(cx, &fx, "focus-ring").is_none(),
        "no ring after a click"
    );
    let row = row_of(cx, &fx, "notes.md");
    let y = f32::from(row.center().y);
    let fill = top(cx, &fx, point(f32::from(row.left()) + 6.0, y));
    assert!(
        is(fill.first(), c(t.selection())),
        "soft selection fill {}",
        describe(&fill)
    );
    let edge = top(cx, &fx, point(f32::from(row.left()) + 1.0, y));
    assert!(
        !is(edge.first(), c(t.accent)),
        "no 3px accent bar (#2261): {}",
        describe(&edge)
    );
}

/// Focus coming back from the palette follows the keys that closed it
/// (the parity capture `main-details`); a view switch re-seats focus on the
/// cursor row (dev #2145: `main-list`, `narrow-tiles`, `peek-list`), a
/// palette Split Pane Right rings the new pane's row (`split-pane-hover`),
/// and a new tab restores the ring as it was (`tabs-3`, #1729).
#[gpui_kit::test]
fn the_ring_after_the_palette_a_view_switch_and_a_new_tab_follows_the_webview(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx, 1200., |s| {
        s.view_mode = "details".into();
        s.folder_peek = false;
    });
    let palette = |cx: &mut TestAppContext, label: &str| {
        cx.update_window(fx.handle, |_, w, cx| w.press("ctrl-shift-p", cx))
            .unwrap();
        settle(cx, &fx);
        cx.simulate_input(fx.handle, label);
        settle(cx, &fx);
        cx.update_window(fx.handle, |_, w, cx| w.press("enter", cx))
            .unwrap();
        settle(cx, &fx);
    };
    // Already in Details: focus comes back after keys, with the ring.
    palette(cx, "Details View");
    assert!(
        find(cx, &fx, "focus-ring").is_some(),
        "the palette's keys light the row focus returns to"
    );
    // A real switch re-seats focus on the cursor row: the ring stays, in
    // every view, and a later palette command keeps it.
    for view in ["List View", "Tiles View", "Details View"] {
        palette(cx, view);
        assert!(find(cx, &fx, "focus-ring").is_some(), "{view}: ringed");
    }
    palette(cx, "Toggle Hidden Files");
    assert!(
        find(cx, &fx, "focus-ring").is_some(),
        "kept after a command"
    );
    // After a click a switch from the keyboard still rings: the re-seat is
    // script focus after a key.
    let id = entry_id(cx, &fx, "notes.md");
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    settle(cx, &fx);
    palette(cx, "List View");
    assert!(find(cx, &fx, "focus-ring").is_some(), "List after a click");
    palette(cx, "Details View");
    // A palette split after a click: the palette's return lights the row
    // and the new pane's first row restores that ring.
    let id = entry_id(cx, &fx, "notes.md");
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    settle(cx, &fx);
    assert!(
        find(cx, &fx, "focus-ring").is_none(),
        "no ring after the click"
    );
    palette(cx, "Split Pane Right");
    let panes = cx.read_entity(&fx.ws, |ws, _| ws.workspace().active_tab().panes().len());
    assert_eq!(panes, 2, "the palette split the pane");
    assert!(
        find(cx, &fx, "focus-ring").is_some(),
        "the new pane's row is ringed"
    );

    // A new tab restores what the last row showed: here the ring...
    cx.update_window(fx.handle, |_, w, cx| w.press("ctrl-t", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(find(cx, &fx, "focus-ring").is_some(), "kept across Ctrl+T");
    // ...and after a click, none, though Ctrl+T is a key.
    let id = entry_id(cx, &fx, "notes.md");
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| w.press("ctrl-t", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(
        find(cx, &fx, "focus-ring").is_none(),
        "Ctrl+T after a click restores no ring"
    );
}

/// A folder opened or left from the keyboard focuses its row by script
/// after a key press, so the ring shows even after a click (the WebView
/// keeps the browser's heuristic for navigation); a palette command that
/// opens a tab restores the state the palette's own return left (#1729),
/// which after its keys is the ring.
#[gpui_kit::test]
fn keyboard_navigation_lights_the_ring_and_a_palette_new_tab_restores_it(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |s| {
        s.view_mode = "details".into();
        s.folder_peek = false;
    });
    let docs = entry_id(cx, &fx, "Documents");
    cx.update_window(fx.handle, |_, w, cx| w.click(docs, cx))
        .unwrap();
    settle(cx, &fx);
    assert!(find(cx, &fx, "focus-ring").is_none(), "a click: no ring");
    cx.update_window(fx.handle, |_, w, cx| w.press("enter", cx))
        .unwrap();
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| w.press("ctrl-alt-up", cx))
        .unwrap();
    settle(cx, &fx);
    assert_eq!(selected(cx, &fx), ["Documents"], "back where it came from");
    assert!(
        find(cx, &fx, "focus-ring").is_some(),
        "Enter then Go Up: the folder's row has the ring"
    );

    let notes = entry_id(cx, &fx, "notes.md");
    cx.update_window(fx.handle, |_, w, cx| w.click(notes, cx))
        .unwrap();
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| w.press("ctrl-shift-p", cx))
        .unwrap();
    settle(cx, &fx);
    cx.simulate_input(fx.handle, "New Tab");
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| w.press("enter", cx))
        .unwrap();
    settle(cx, &fx);
    let tabs = cx.read_entity(&fx.ws, |ws, _| ws.workspace().tabs().len());
    assert_eq!(tabs, 2, "the palette opened a tab");
    assert!(
        find(cx, &fx, "focus-ring").is_some(),
        "a palette New Tab restores the ring the palette's return lit"
    );
}

// ── Command palette and Quick Open ─────────────────────────────────────────

fn picker_labels(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    cx.read_entity(&fx.ws, |ws, cx| {
        ws.picker().expect("picker open").read(cx).item_labels()
    })
}

/// `Modal.svelte` top-aligned: `15vh` under the WebView's CSS zoom, so the
/// box sits 0.15 × zoom of the window down (the capture: ~210px of 1000 at
/// 140%); the empty field's prompt is `--text-tertiary`.
#[gpui_kit::test]
fn the_palette_and_quick_open_open_where_the_webview_puts_them(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |_| {});
    for zoom in [100u32, 140] {
        set_zoom(cx, &fx, zoom);
        for (open, prompt) in [
            (CommandId::CommandPalette, "Type a command..."),
            (CommandId::QuickOpen, "Search files..."),
        ] {
            run(cx, &fx, open);
            let picker = get(cx, &fx, "picker");
            let want = 720.0 * 0.15 * zoom as f32 / 100.0;
            assert!(
                (f32::from(picker.top()) - want).abs() <= 1.0,
                "{open:?} at {zoom}%: {picker:?}, want top {want}"
            );
            // The prompt is the field's own placeholder, painted in
            // `--text-tertiary` (TXT-R3), not the theme's muted colour.
            let (text, colour) = cx.read_entity(&fx.ws, |ws, cx| {
                let input = ws.picker().expect("open").read(cx).prompt_input().clone();
                let s = input.read(cx);
                (
                    s.presentation().placeholder().to_string(),
                    s.placeholder_paint_color(),
                )
            });
            assert_eq!(text, prompt, "{open:?}: its prompt");
            assert_eq!(colour, c(tokens(cx).text_tertiary), "{open:?}: tertiary");
            assert!(
                !texts_in(cx, &fx, "picker-input-row").contains(&prompt.to_string()),
                "{open:?}: no second prompt drawn over the field"
            );
            cx.update_window(fx.handle, |_, w, cx| w.press("escape", cx))
                .unwrap();
            settle(cx, &fx);
        }
    }
}

/// The open picker's boxes in window pixels: the card, its header row (its
/// 1px divider is the row's bottom edge), the list and the first `rows`
/// rows.
struct PickerBoxes {
    card: Bounds<Pixels>,
    header: Bounds<Pixels>,
    list: Bounds<Pixels>,
    rows: Vec<Bounds<Pixels>>,
}

fn picker_boxes(cx: &mut TestAppContext, fx: &Fixture, rows: usize) -> PickerBoxes {
    let rows = cx
        .update_window(fx.handle, |_, w, _| {
            (0..rows)
                .map_while(|i| w.try_find(("picker-item", i)).map(|e| e.bounds()))
                .collect()
        })
        .unwrap();
    PickerBoxes {
        card: get(cx, fx, "picker"),
        header: get(cx, fx, "picker-input-row"),
        list: get(cx, fx, "picker-list"),
        rows,
    }
}

/// A 1600x1000 window (the parity capture's), `settings` applied.
fn capture_fixture(
    cx: &mut TestAppContext,
    settings: impl FnOnce(&mut explorer_gpui::domain::settings::Settings),
) -> Fixture {
    let fx = fixture(cx, 1600., settings);
    cx.simulate_window_resize(fx.handle, size(px(1600.), px(1000.)));
    settle(cx, &fx);
    fx
}

/// `a` and `b` (window pixels) within `tol` window pixels.
fn close(a: Pixels, b: f32, tol: f32) -> bool {
    (f32::from(a) - b).abs() <= tol
}

/// `CommandPalette.svelte` (PX2-N3, N4, N6), run `2026-12-11-013409`:
/// - `.search-container` is 16px padding round the 18px ">" on the page's
///   1.5 line (27px): its divider sits 59 CSS px under the card's top edge
///   (y294 at 140%, where GPUI drew 292).
/// - rows are 38 CSS px (#2567) and, as WebKit's, laid out in fractions: a
///   53.2px pitch at 140%, so row 8 is 425.6px down, not 8 x 53.
/// - `.commands-container { overflow-y: auto }` reserves the 8px scrollbar
///   gutter when the list overflows, so rows end 6 + 8 CSS px inside the
///   list; a list that fits keeps the full width.
#[gpui_kit::test]
fn the_palette_header_rows_and_gutter_follow_the_webview(cx: &mut TestAppContext) {
    let fx = capture_fixture(cx, |_| {});
    for zoom in [100u32, 140] {
        set_zoom(cx, &fx, zoom);
        let z = zoom as f32 / 100.0;
        run(cx, &fx, CommandId::CommandPalette);
        // One group without headings.
        cx.simulate_input(fx.handle, "toggle");
        settle(cx, &fx);
        let b = picker_boxes(cx, &fx, 9);
        let divider = f32::from(b.header.bottom()) - 1.0;
        let top = f32::from(b.card.top()) + 1.0;
        assert!(
            (divider - top - 59.0 * z).abs() <= 0.75,
            "{zoom}%: header {} px, want {} ({:?} in {:?})",
            divider - top,
            59.0 * z,
            b.header,
            b.card
        );
        assert_eq!(b.rows.len(), 9, "{zoom}%: nine rows drawn");
        let first = b.rows[0];
        for (k, row) in b.rows.iter().enumerate().skip(1) {
            let want = f32::from(first.top()) + k as f32 * 38.0 * z;
            assert!(
                close(row.top(), want, 0.75),
                "{zoom}%: row {k} at {:?}, want {want} (pitch {})",
                row.top(),
                38.0 * z
            );
        }
        let gutter_right = f32::from(b.list.right()) - 14.0 * z;
        assert!(
            close(first.right(), gutter_right, 0.75),
            "{zoom}%: an overflowing list keeps its gutter: row ends {:?}, want {gutter_right}",
            first.right()
        );
        // The highlight scrolls into view (`scrollIntoView({ block:
        // "nearest" })`): Up from the first row wraps to the last.
        let last = picker_labels(cx, &fx).len() - 1;
        for (key, row) in [("up", last), ("down", 0)] {
            cx.update_window(fx.handle, |_, w, cx| w.press(key, cx))
                .unwrap();
            settle(cx, &fx);
            let shown = find(cx, &fx, ("picker-item", row)).expect("row drawn");
            assert!(
                shown.top() >= b.list.top() - px(0.5)
                    && shown.bottom() <= b.list.bottom() + px(0.5),
                "{zoom}%: {key} shows row {row}: {shown:?} in {:?}",
                b.list
            );
        }
        // A query that leaves a few rows: no overflow, no gutter.
        press(cx, &fx, "ctrl-a");
        cx.simulate_input(fx.handle, "rename");
        settle(cx, &fx);
        let b = picker_boxes(cx, &fx, 1);
        let full_right = f32::from(b.list.right()) - 6.0 * z;
        assert!(
            close(b.rows[0].right(), full_right, 0.75),
            "{zoom}%: a list that fits spans it: row ends {:?}, want {full_right}",
            b.rows[0].right()
        );
        cx.update_window(fx.handle, |_, w, cx| w.press("escape", cx))
            .unwrap();
        settle(cx, &fx);
    }
}

/// The lines a picker row's debug block shows (`palette-debug-<ix>` /
/// `quick-open-debug-<ix>`), in order, with their bounds.
fn debug_lines(cx: &mut TestAppContext, fx: &Fixture, id: String) -> Vec<(String, Bounds<Pixels>)> {
    let id = ElementId::Name(SharedString::from(id));
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible() && t.path().contains(&id))
            .map(|t| (t.text().to_string(), t.bounds()))
            .collect()
    })
    .unwrap()
}

/// PX2-N5: the per-row "0" is `CommandPalette.svelte`'s
/// `.debug-breakdown` (`:212-222`), shown while Quick Open's debug toggle
/// (`settingsStore.quickOpenDebug`) is on: the row's total score, then its
/// fuzzy and frecency parts when non-zero. An empty query scores a command
/// its frecency (`total: Math.round(frecency * 100)`), 0 for one never run
/// (row 1 here; opening the palette ranks Command Palette first, PQO-R1);
/// a query scores by `scoreCommand`, all of it fuzzy for a command never
/// run. The block sits left of the shortcut, 12px from it, inside the row.
#[gpui_kit::test]
fn the_palette_shows_each_rows_score_while_debug_is_on(cx: &mut TestAppContext) {
    let fx = capture_fixture(cx, |s| s.quick_open_debug = true);
    for zoom in [100u32, 140] {
        set_zoom(cx, &fx, zoom);
        let z = zoom as f32 / 100.0;
        run(cx, &fx, CommandId::CommandPalette);
        let labels = picker_labels(cx, &fx);
        let lines = debug_lines(cx, &fx, "palette-debug-1".into());
        assert_eq!(
            lines.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(),
            ["0"],
            "{zoom}%: {} with an empty query",
            labels[1]
        );
        // Focus Address Bar has a shortcut: the block ends 12px before it.
        let row = picker_boxes(cx, &fx, 2).rows[1];
        let block = find(cx, &fx, SharedString::from("palette-debug-1")).expect("block");
        assert!(
            block.left() > row.left() && block.right() < row.right(),
            "{zoom}%: {block:?} in {row:?}"
        );
        cx.simulate_input(fx.handle, "rename");
        settle(cx, &fx);
        let lines = debug_lines(cx, &fx, "palette-debug-0".into());
        let texts: Vec<&str> = lines.iter().map(|l| l.0.as_str()).collect();
        let total: u32 = texts
            .first()
            .and_then(|t| t.parse().ok())
            .unwrap_or_else(|| panic!("{zoom}%: a total in {lines:?}"));
        assert!(total > 0, "{zoom}%: {texts:?}");
        assert_eq!(
            texts,
            [total.to_string(), format!("fuzzy:{total}")],
            "{zoom}%"
        );
        // `display: flex; gap: 6px` in one row.
        let (a, b) = (lines[0].1, lines[1].1);
        assert!(
            close(b.left() - a.right(), 6.0 * z, 0.75) && close(a.top(), f32::from(b.top()), 0.75),
            "{zoom}%: {a:?} then {b:?}"
        );
        cx.update_window(fx.handle, |_, w, cx| w.press("escape", cx))
            .unwrap();
        settle(cx, &fx);
    }
    cx.update(|cx| AppState::update_settings(cx, |s| s.quick_open_debug = false));
    run(cx, &fx, CommandId::CommandPalette);
    assert!(
        find(cx, &fx, SharedString::from("palette-debug-0")).is_none(),
        "no block with debug off"
    );
}

/// `QuickOpen.svelte` (PX2-N7, PX2-N8), run `2026-12-11-013409`:
/// - `.search-container`: 16px padding round the 16px input on a CSS
///   `normal` line (19.375px): the divider 51.375 CSS px under the card's
///   top (y283 at 140%).
/// - a row is one 38px line (#2567), or its debug block and 10px either
///   side; the list is its 6px padding round them, and ends the box.
/// - `.debug-breakdown`: 9px monospace at line-height 1.2 (10.8px lines),
///   1px apart, the total an 11px `<b>` (13.2px line).
#[gpui_kit::test]
fn quick_open_rows_box_and_debug_block_follow_the_webview(cx: &mut TestAppContext) {
    let fx = capture_fixture(cx, |s| s.quick_open_debug = true);
    for zoom in [100u32, 140] {
        set_zoom(cx, &fx, zoom);
        let z = zoom as f32 / 100.0;
        run(cx, &fx, CommandId::QuickOpen);
        cx.simulate_input(fx.handle, "o");
        cx.executor().advance_clock(Duration::from_millis(400));
        settle(cx, &fx);
        let b = picker_boxes(cx, &fx, 8);
        let n = b.rows.len();
        assert!(n >= 2, "{zoom}%: rows for \"o\"");
        let divider = f32::from(b.header.bottom()) - 1.0;
        let top = f32::from(b.card.top()) + 1.0;
        let header = 32.0 + 16.0 * 1.2109375;
        assert!(
            (divider - top - header * z).abs() <= 0.75,
            "{zoom}%: header {}, want {}",
            divider - top,
            header * z
        );
        // Row heights in window px, worked out from the CSS: 56.8px with a
        // three-line debug block (10 + 13.2 + 2 x (1 + 10.8) + 10), 68.6px
        // with four lines; 79.52 and 96.04 at 140%.
        let (base, tall) = match zoom {
            100 => (56.8, 68.6),
            _ => (79.52, 96.04),
        };
        let heights: Vec<f32> = (0..n)
            .map(
                |k| match debug_lines(cx, &fx, format!("quick-open-debug-{k}")).len() {
                    3 => base,
                    4 => tall,
                    parts => panic!("{zoom}%: row {k} has {parts} debug lines"),
                },
            )
            .collect();
        assert!(
            heights.contains(&base) && heights.contains(&tall),
            "{zoom}%: the fixture has a three-line block and a four-line one: {heights:?}"
        );
        let mut want = f32::from(b.rows[0].top());
        for (k, row) in b.rows.iter().enumerate() {
            assert!(
                close(row.top(), want, 0.75),
                "{zoom}%: row {k} at {:?}, want {want} ({heights:?})",
                row.top()
            );
            want += heights[k];
        }
        let rows: f32 = heights.iter().sum();
        assert!(
            close(b.list.size.height, 12.0 * z + rows, 0.75),
            "{zoom}%: list {:?} for rows {heights:?}",
            b.list
        );
        assert!(
            close(b.card.bottom(), f32::from(b.list.bottom()) + 1.0, 0.75),
            "{zoom}%: the list {:?} ends {:?}",
            b.list,
            b.card
        );
        let lines = debug_lines(cx, &fx, "quick-open-debug-0".into());
        assert!(lines.len() >= 2, "{zoom}%: {lines:?}");
        let block = find(cx, &fx, SharedString::from("quick-open-debug-0")).expect("block");
        let want = 13.2 + (lines.len() - 1) as f32 * (1.0 + 10.8);
        // Each text line rounds up to a whole pixel.
        assert!(
            (f32::from(block.size.height) - want * z).abs() <= lines.len() as f32,
            "{zoom}%: block {:?} for {} lines, want {}",
            block,
            lines.len(),
            want * z
        );
        assert!(
            close(lines[0].1.size.height, 13.2 * z, 1.0)
                && close(lines[1].1.size.height, 10.8 * z, 1.0),
            "{zoom}%: the total's line and a part's: {lines:?}"
        );
        cx.update_window(fx.handle, |_, w, cx| w.press("escape", cx))
            .unwrap();
        settle(cx, &fx);
    }
}

/// PX4-N2 (`QuickOpen.svelte:620-641` `.debug-breakdown { font-family:
/// monospace; font-size: 9px }`, its total an 11px `<b>`): WebKit sets the
/// zoomed sizes as they are (12.6px and 15.4px at 140%), so each debug
/// line is exactly 1.4 times as wide as at 100%. Rounding the sizes to
/// whole pixels (13px, 15px) set the parts 3% wider and the total 3%
/// narrower.
#[gpui_kit::test]
fn quick_open_debug_lines_scale_with_the_zoom_unrounded(cx: &mut TestAppContext) {
    let fx = capture_fixture(cx, |s| s.quick_open_debug = true);
    let mut widths = Vec::new();
    for zoom in [100u32, 140] {
        set_zoom(cx, &fx, zoom);
        run(cx, &fx, CommandId::QuickOpen);
        cx.simulate_input(fx.handle, "o");
        cx.executor().advance_clock(Duration::from_millis(400));
        await_quick_open(cx, &fx);
        let lines = debug_lines(cx, &fx, "quick-open-debug-0".into());
        assert!(lines.len() >= 2, "{zoom}%: {lines:?}");
        widths.push(lines);
        cx.update_window(fx.handle, |_, w, cx| w.press("escape", cx))
            .unwrap();
        settle(cx, &fx);
    }
    let (at100, at140) = (&widths[0], &widths[1]);
    assert_eq!(
        at100.iter().map(|l| &l.0).collect::<Vec<_>>(),
        at140.iter().map(|l| &l.0).collect::<Vec<_>>(),
        "the same lines at both zooms"
    );
    // A text's box is its width rounded up to a whole pixel, at each zoom:
    // `b = ceil(1.4 w)`, `a = ceil(w)`, so `b - 1.4 a` lies in (-1.4, 1).
    // (The bound was `|b - 1.4 a| <= 1`, which a line whose 100% width just
    // passes a pixel breaks once the body's tracking narrows it, batch
    // TEXT.) Rounded type ran past it: a 9-glyph part was 2px over at 13px,
    // "fuzzy:96" 63px for 61.6.
    for (a, b) in at100.iter().zip(at140) {
        let (text, a, b) = (&b.0, f32::from(a.1.size.width), f32::from(b.1.size.width));
        let d = b - a * 1.4;
        assert!(
            d > -1.4 && d < 1.0,
            "{text:?}: {b}px at 140%, want ceil(1.4 w) for ceil(w) = {a}"
        );
    }
}

/// Opens the palette and gives it `n` Git targets, as a graph pane does
/// (four rows per commit up to 50 commits, two per local branch and per
/// stash, `Picker::set_git_targets`). Returns the picker and its row count.
fn long_palette(
    cx: &mut TestAppContext,
    fx: &Fixture,
    n: usize,
) -> (Entity<explorer_gpui::ui::picker::Picker>, usize) {
    use explorer_gpui::domain::git_graph::{PaletteAction, PaletteTarget};
    run(cx, fx, CommandId::CommandPalette);
    let picker = cx.read_entity(&fx.ws, |ws, _| ws.picker().expect("open"));
    let targets: Vec<PaletteTarget> = (0..n)
        .map(|i| PaletteTarget {
            id: format!("git.palette.jump.c{i:04}"),
            label: format!("Git: Jump to Commit c{i:04}"),
            action: PaletteAction::JumpToCommit(format!("c{i:04}")),
        })
        .collect();
    picker.update(cx, |p, cx| {
        p.set_git_targets(
            explorer_gpui::domain::commands::Availability::default(),
            targets,
            cx,
        )
    });
    settle(cx, fx);
    let total = picker_labels(cx, fx).len();
    (picker, total)
}

/// The picker rows drawn in the last frame, by index.
fn built_rows(cx: &mut TestAppContext, fx: &Fixture, total: usize) -> Vec<(usize, Bounds<Pixels>)> {
    cx.update_window(fx.handle, |_, w, _| {
        (0..total)
            .filter_map(|i| w.try_find(("picker-item", i)).map(|e| (i, e.bounds())))
            .collect()
    })
    .unwrap()
}

/// A palette over a graph pane can list thousands of rows; every frame
/// (the caret's blink, a hover, a wheel step, the spinner) rebuilt all of
/// them once the list stopped using `uniform_list` (batch PQO review). Only
/// the rows in view and a few either side are built, and the rows in view
/// stay right through the wheel, the scrollbar's thumb, the keyboard and a
/// click.
#[gpui_kit::test]
fn a_long_palette_builds_only_the_rows_in_view(cx: &mut TestAppContext) {
    let fx = capture_fixture(cx, |_| {});
    for zoom in [100u32, 140] {
        set_zoom(cx, &fx, zoom);
        let z = zoom as f32 / 100.0;
        let (picker, total) = long_palette(cx, &fx, 2000);
        assert!(total > 2000, "{zoom}%: {total} rows");
        let list = get(cx, &fx, "picker-list");
        // 400px of 38px rows: ten in view and part of an eleventh, so twice
        // that bounds the view and its overscan.
        let bound = 22;
        let covers = |built: &[(usize, Bounds<Pixels>)], y: Pixels| {
            built.iter().any(|(_, b)| b.top() <= y && b.bottom() > y)
        };
        let check = |cx: &mut TestAppContext, what: &str| {
            let built = built_rows(cx, &fx, total);
            assert!(
                built.len() <= bound,
                "{zoom}%, {what}: {} rows built of {total}",
                built.len()
            );
            // Past the first group's heading.
            for y in [list.top() + px(40. * z), list.bottom() - px(9. * z)] {
                assert!(
                    covers(&built, y),
                    "{zoom}%, {what}: no row at y {y:?}: {:?}",
                    built.iter().map(|(i, _)| *i).collect::<Vec<_>>()
                );
            }
            built
        };
        let built = check(cx, "opened");
        assert_eq!(built[0].0, 0, "{zoom}%: the first row");

        // The keyboard: Up from the first row wraps to the last.
        cx.update_window(fx.handle, |_, w, cx| w.press("up", cx))
            .unwrap();
        settle(cx, &fx);
        let built = check(cx, "Up to the last row");
        let last = built
            .iter()
            .find(|(i, _)| *i == total - 1)
            .expect("last built");
        assert!(
            last.1.bottom() <= list.bottom() + px(0.5),
            "{zoom}%: {last:?}"
        );

        // The scrollbar: drag the thumb from the bottom to the top.
        let x = list.right() - px(4. * z);
        common::drag(
            cx,
            fx.handle,
            point(x, list.bottom() - px(12. * z)),
            point(x, list.top() - px(200.)),
        );
        settle(cx, &fx);
        let built = check(cx, "thumb dragged to the top");
        assert_eq!(built[0].0, 0, "{zoom}%: back at the first row");

        // The wheel: half way down.
        let by = 1000.0 * 38.0 * z;
        cx.update_window(fx.handle, |_, w, cx| {
            w.scroll(
                "picker-scroll",
                gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-by))),
                cx,
            )
        })
        .unwrap();
        settle(cx, &fx);
        let built = check(cx, "wheel");
        let (mid, _) = built
            .iter()
            .copied()
            .find(|(_, b)| b.top() > list.top() + px(38. * z))
            .expect("a row in view");
        assert!((985..1005).contains(&mid), "{zoom}%: row {mid} at the top");

        // A click on a row built after the scroll runs that row.
        let ran = Rc::new(std::cell::RefCell::new(Vec::new()));
        let rec = ran.clone();
        cx.update(|cx| {
            cx.subscribe(
                &picker,
                move |_, e: &explorer_gpui::ui::picker::PickerEvent, _| {
                    rec.borrow_mut().push(e.clone())
                },
            )
            .detach()
        });
        let label = picker_labels(cx, &fx)[mid].clone();
        cx.update_window(fx.handle, |_, w, cx| w.click(("picker-item", mid), cx))
            .unwrap();
        settle(cx, &fx);
        let commit = label.rsplit(' ').next().unwrap().to_string();
        assert_eq!(
            ran.borrow().as_slice(),
            [explorer_gpui::ui::picker::PickerEvent::RunGitTarget(
                explorer_gpui::domain::git_graph::PaletteAction::JumpToCommit(commit)
            )],
            "{zoom}%: clicked {label}"
        );
        if cx.read_entity(&fx.ws, |ws, _| ws.picker().is_some()) {
            cx.update_window(fx.handle, |_, w, cx| w.press("escape", cx))
                .unwrap();
            settle(cx, &fx);
        }
    }
}

/// PX6-N3: `.downvote-btn` (`QuickOpen.svelte:572-590`) is a 24px square
/// with no padding, pulled 4px into the row's 10px gap (`margin-left:
/// -4px`, `:580`): it ends at the row's 10px padding and starts 6px after
/// the debug block. GPUI drew a 22px box (4px round the 14px glyph) a
/// full 12px on, so the block and the name's column ended 2px short.
#[gpui_kit::test]
fn quick_open_downvote_is_a_24px_square_pulled_into_its_gap(cx: &mut TestAppContext) {
    use common::layout::observed;
    let fx = capture_fixture(cx, |s| s.quick_open_debug = true);
    for zoom in [100u32, 140, 175] {
        set_zoom(cx, &fx, zoom);
        let z = zoom as f32 / 100.0;
        run(cx, &fx, CommandId::QuickOpen);
        cx.simulate_input(fx.handle, "o");
        cx.executor().advance_clock(Duration::from_millis(400));
        settle(cx, &fx);
        let els = cx
            .update_window(fx.handle, |_, w, _| observed(w, "picker"))
            .unwrap();
        let find = |id: String| els.iter().find(|o| o.id() == id).map(|o| o.rect);
        let mut checked = 0;
        while let Some(row) = find(format!("picker-item-{checked}")) {
            let k = checked;
            let button = find(format!("quick-open-downvote-{k}")).expect("downvote");
            let debug = find(format!("quick-open-debug-{k}")).expect("debug block");
            let ctx = format!("{zoom}%, row {k}: row {row:?}, button {button:?}, debug {debug:?}");
            assert!(
                (button.width() - 24.0 * z).abs() <= 1.0
                    && (button.height() - 24.0 * z).abs() <= 1.0,
                "{ctx}: a 24px square"
            );
            assert!(
                (row.x1 - 10.0 * z - button.x1).abs() <= 1.0,
                "{ctx}: ends at the padding"
            );
            assert!(
                (button.x0 - debug.x1 - 6.0 * z).abs() <= 1.0,
                "{ctx}: 10px gap less the 4px pull"
            );
            checked += 1;
        }
        assert!(checked >= 2, "{zoom}%: rows for \"o\"");
        press(cx, &fx, "escape");
    }
}

/// PX6-N7: with nothing typed and no recents, `.no-results.hint`
/// (`QuickOpen.svelte:374-375`, CSS `:611-620`) is 24px padding round a
/// 14px line on the page's 1.5: 69px, 96.6 at 140%, where GPUI's rounded
/// padding and line made 98 (the modal 2px taller). The hint sits
/// right under the header and ends the box at each zoom.
#[gpui_kit::test]
fn quick_open_empty_hint_box_is_the_css_height(cx: &mut TestAppContext) {
    use common::layout::{self, Axis, Rect, Role};
    let fx = capture_fixture(cx, |_| {});
    // Opening the fixture's folder made it a recent entry.
    cx.update(|cx| AppState::update_store(cx, |s| s.clear_recent()));
    for zoom in [100u32, 140, 175] {
        set_zoom(cx, &fx, zoom);
        let z = zoom as f32 / 100.0;
        run(cx, &fx, CommandId::QuickOpen);
        assert_eq!(
            texts_of(cx, &fx, "picker-empty"),
            ["Start typing to search files..."],
            "{zoom}%: no recents, the hint; rows {:?}",
            picker_labels(cx, &fx)
        );
        let header = Rect::of(get(cx, &fx, "picker-input-row"));
        let empty = Rect::of(get(cx, &fx, "picker-empty"));
        let card = Rect::of(get(cx, &fx, "picker"));
        let ctx = format!("{zoom}%: header {header:?}, hint {empty:?}, card {card:?}");
        assert!(
            (empty.height() - 69.0 * z).abs() <= 0.5,
            "{ctx}: the hint box is 69px"
        );
        assert!(
            (empty.y0 - header.y1).abs() <= 0.5,
            "{ctx}: under the header"
        );
        assert!(
            (card.y1 - 1. - empty.y1).abs() <= 0.75,
            "{ctx}: it ends the box"
        );
        let surface = cx
            .update_window(fx.handle, |_, w, _| {
                layout::collect(w, "quick open", &["picker"], card, Axis::Y, |id| {
                    matches!(id, "picker-input-row" | "picker-empty").then_some(Role::Item)
                })
            })
            .unwrap();
        assert_eq!(surface.nodes.len(), 2, "{ctx}");
        layout::assert_clean(&surface, &ctx);
        press(cx, &fx, "escape");
    }
}

/// The palette and Quick Open lists as layout surfaces (PX2-N4, N6, N7):
/// rows inside the list and apart, spanning it less its 6px padding and,
/// while the bar shows, its gutter; nothing under the scrollbar; each
/// row's parts and texts inside it. At 900 and 1600px, 100 and 140%, with
/// the debug blocks off and on.
#[gpui_kit::test]
fn the_picker_lists_keep_their_rows_clean_at_every_size(cx: &mut TestAppContext) {
    use common::layout::{self, Axis, Rect, Role, Span};
    let fx = capture_fixture(cx, |_| {});
    // A recent file, for the empty Quick Open.
    let root = cx.read_entity(&fx.ws, |ws, cx| {
        ws.active_pane().read(cx).state.path().to_string()
    });
    cx.update(|cx| {
        AppState::update_store(cx, |s| {
            s.add_recent(
                &explorer_gpui::domain::paths::join(&root, "notes.md"),
                false,
            )
        })
    });
    for debug in [false, true] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.quick_open_debug = debug));
        for width in [900.0f32, 1600.] {
            cx.simulate_window_resize(fx.handle, size(px(width), px(1000.)));
            for zoom in [100u32, 140] {
                set_zoom(cx, &fx, zoom);
                let z = zoom as f32 / 100.0;
                for (open, query) in [
                    (CommandId::CommandPalette, ""),
                    (CommandId::CommandPalette, "rename"),
                    // The switches and values (PQO-R2, #2567).
                    (CommandId::CommandPalette, "toggle"),
                    (CommandId::QuickOpen, ""),
                    (CommandId::QuickOpen, "o"),
                ] {
                    run(cx, &fx, open);
                    if !query.is_empty() {
                        cx.simulate_input(fx.handle, query);
                        cx.executor().advance_clock(Duration::from_millis(400));
                        settle(cx, &fx);
                    }
                    let context = format!("{open:?} {query:?}, debug {debug}, {width}px, {zoom}%");
                    let mut surface = cx
                        .update_window(fx.handle, |_, w, _| {
                            let list = Rect::of(w.find("picker-list").bounds());
                            layout::collect(w, "picker", &["picker-list"], list, Axis::Y, |id| {
                                if id.starts_with("picker-item-")
                                    || id.starts_with("palette-section-")
                                {
                                    Some(Role::Item)
                                } else if id.starts_with("palette-debug-")
                                    || id.starts_with("palette-toggle-")
                                    || id.starts_with("quick-open-debug-")
                                    || id.starts_with("palette-value-")
                                    || id.starts_with("key-cap-")
                                    || id.starts_with("quick-open-downvote-")
                                {
                                    Some(Role::Part)
                                } else {
                                    None
                                }
                            })
                        })
                        .unwrap();
                    let rows: Vec<Rect> = surface
                        .nodes
                        .iter()
                        .filter(|n| n.role == Role::Item)
                        .map(|n| n.rect)
                        .collect();
                    assert!(!rows.is_empty(), "{context}: rows");
                    let gutter = if surface.bars.is_empty() { 0.0 } else { 8.0 };
                    surface.spans.push(Span {
                        name: "picker rows".into(),
                        x0: surface.content.x0 + 6.0 * z,
                        x1: surface.content.x1 - (6.0 + gutter) * z,
                        rows,
                    });
                    layout::assert_clean(&surface, &context);
                    cx.update_window(fx.handle, |_, w, cx| w.press("escape", cx))
                        .unwrap();
                    settle(cx, &fx);
                }
            }
        }
    }
}

/// `navigation-commands.ts` and friends: the palette leaves out commands
/// that cannot run (`when`), such as Go Back and Go Forward with no
/// history; they appear once they can.
#[gpui_kit::test]
fn the_palette_offers_only_commands_that_can_run(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |_| {});
    run(cx, &fx, CommandId::CommandPalette);
    let labels = picker_labels(cx, &fx);
    for gone in ["Go Back", "Go Forward", "Next Tab", "Reopen Closed Tab"] {
        assert!(!labels.iter().any(|l| l == gone), "{gone} in {labels:?}");
    }
    assert!(labels.iter().any(|l| l == "Go Up"), "{labels:?}");
    cx.update_window(fx.handle, |_, w, cx| w.press("escape", cx))
        .unwrap();
    settle(cx, &fx);
    let docs = cx.read_entity(&fx.ws, |ws, cx| {
        format!(
            "{}/Documents",
            ws.active_pane().read(cx).state.path().trim_end_matches('/')
        )
    });
    cx.dispatch_action(fx.handle, explorer_gpui::ui::workspace::NavigateTo(docs));
    settle(cx, &fx);
    run(cx, &fx, CommandId::CommandPalette);
    let labels = picker_labels(cx, &fx);
    assert!(labels.iter().any(|l| l == "Go Back"), "{labels:?}");
    assert!(!labels.iter().any(|l| l == "Go Forward"), "{labels:?}");
}

// ── Narrow windows and List columns ─────────────────────────────────────────

/// `NavigationBar.svelte`: `@container (max-width: 400px)` hides the
/// navigation buttons. At 900px and 140% the bar's content is ~383px wide.
#[gpui_kit::test]
fn a_narrow_navigation_bar_drops_its_buttons(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1600., |s| s.zoom_level = 140.);
    assert!(find(cx, &fx, "nav-controls").is_some(), "1600px: shown");
    assert!(find(cx, &fx, "back").is_some());
    cx.simulate_window_resize(fx.handle, size(px(900.), px(700.)));
    settle(cx, &fx);
    assert!(find(cx, &fx, "nav-controls").is_none(), "900px: hidden");
    assert!(find(cx, &fx, "back").is_none());
    cx.simulate_window_resize(fx.handle, size(px(1600.), px(700.)));
    settle(cx, &fx);
    assert!(find(cx, &fx, "nav-controls").is_some(), "back again");
}

/// At 900px and 140% the WebView shows the Resolution header whole; the
/// inset card cost GPUI 12px and cut it mid-glyph.
#[gpui_kit::test]
fn a_narrow_details_view_shows_the_resolution_header_whole(cx: &mut TestAppContext) {
    let fx = fixture(cx, 900., |s| {
        s.zoom_level = 140.;
        s.view_mode = "details".into();
        s.column_visibility.resolution = true;
        s.column_visibility.date = false;
        s.column_visibility.kind = false;
        s.column_visibility.size = false;
        s.column_visibility.length = false;
        s.column_visibility.opened = false;
    });
    // Enough rows for the vertical scrollbar, whose gutter the grid's
    // viewport gives up, as in the capture.
    let dir = cx.read_entity(&fx.ws, |ws, cx| {
        ws.active_pane().read(cx).state.path().to_string()
    });
    for i in 0..30 {
        fs::write(
            std::path::Path::new(&dir).join(format!("file-{i:02}.txt")),
            "x",
        )
        .unwrap();
    }
    run(cx, &fx, CommandId::Refresh);
    cx.simulate_window_resize(fx.handle, size(px(900.), px(700.)));
    settle(cx, &fx);
    let port = get(cx, &fx, "details-scroll");
    let label = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|t| t.text() == "RESOLUTION")
                .map(|t| t.bounds())
        })
        .unwrap()
        .expect("the Resolution header");
    // The room the visible grid leaves after the label's start, not the
    // label's own width: the test font draws every glyph 0.6em wide, and the
    // header's 0.04em tracking (`--letter-spacing-wide`) adds 0.616px per
    // glyph, so its right edge says nothing about Inter. The inset card took
    // 12 of these 98px (86 left).
    assert!(
        port.right() - label.left() >= px(98.),
        "{label:?} has the WebView's room in the visible grid {port:?}"
    );
}

/// `ListView.svelte`: `floor(contentWidth / listColumnMaxWidth)` columns, in
/// CSS pixels. At 1600px and 140% the pane is ~900 design pixels: three
/// columns, as the WebView shows (the capture showed GPUI with four).
#[gpui_kit::test]
fn classic_list_columns_follow_the_webview_at_the_users_zoom(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1600., |s| {
        s.zoom_level = 140.;
        s.folder_peek = false;
        s.view_mode = "list".into();
        s.list_view_columns = 0;
        s.list_column_max_width = 250.0;
    });
    cx.simulate_window_resize(fx.handle, size(px(1600.), px(1000.)));
    settle(cx, &fx);
    run(cx, &fx, CommandId::ViewList);
    let first = row_of(cx, &fx, "Documents");
    let mut in_row = 0;
    for name in [
        "Documents",
        "Pictures",
        "notes.md",
        "report.pdf",
        "totals.py",
    ] {
        if row_of(cx, &fx, name).top() == first.top() {
            in_row += 1;
        }
    }
    assert_eq!(in_row, 3, "three columns");
}

/// PS-47, pixel run `2026-12-10-235159` (`focus-ring-tab-in`) and
/// `e2e/file-list-backward-focus.spec.ts:100-114`: after a click, WebKit
/// starts sequential navigation from the clicked node, so Shift+Tab then Tab
/// goes on past the list and no row draws the ring (the WebView showed
/// notes.md selected, unringed). The keyboard moving the cursor lights it.
#[gpui_kit::test]
fn shift_tab_then_tab_after_a_click_draws_no_ring_on_the_cursor_row(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |s| {
        s.view_mode = "details".into();
        s.folder_peek = false;
    });
    // Focus events reach an active window only, as a user's keys do.
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    let id = entry_id(cx, &fx, "notes.md");
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    settle(cx, &fx);
    assert!(find(cx, &fx, "focus-ring").is_none(), "a click: no ring");
    cx.update_window(fx.handle, |_, w, cx| w.press("shift-tab", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(find(cx, &fx, "focus-ring").is_none(), "out of the list");
    cx.update_window(fx.handle, |_, w, cx| w.press("tab", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(
        find(cx, &fx, "focus-ring").is_none(),
        "Tab after a click's Shift+Tab: no ring on any row"
    );
    assert_eq!(selected(cx, &fx), ["notes.md"], "Tab selects nothing new");
    cx.update_window(fx.handle, |_, w, cx| w.press("down", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(
        find(cx, &fx, "focus-ring").is_some(),
        "the keyboard moving the cursor brings the ring"
    );
}

/// PS-47, `e2e/file-list-backward-focus.spec.ts:117-135` (`tabIntoFileList`:
/// Tab in "gives the cursor row `:focus-visible`"): with a keyboard start,
/// Shift+Tab out and Tab back in rings the same cursor row.
#[gpui_kit::test]
fn tab_into_the_list_from_the_keyboard_draws_the_ring_on_the_cursor_row(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |s| {
        s.view_mode = "details".into();
        s.folder_peek = false;
    });
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    let id = entry_id(cx, &fx, "notes.md");
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    cx.update_window(fx.handle, |_, w, cx| w.press("down", cx))
        .unwrap();
    settle(cx, &fx);
    let cursor = selected(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| w.press("shift-tab", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(find(cx, &fx, "focus-ring").is_none(), "out of the list");
    cx.update_window(fx.handle, |_, w, cx| w.press("tab", cx))
        .unwrap();
    settle(cx, &fx);
    let ring = find(cx, &fx, "focus-ring").expect("Tab into the list draws the ring");
    assert_eq!(ring, row_of(cx, &fx, &cursor[0]), "on the cursor row");
    assert_eq!(selected(cx, &fx), cursor, "Tab selects nothing new");
}

/// PS-47, from the WebView's source: a keyboard pane switch (Alt+' / Alt+L,
/// Focus Next Pane) changes the active pane as state only; the row that had
/// focus in the pane left is blurred (`PaneContainer.svelte`, #1703) and no
/// row of the new pane is focused, so neither pane draws the ring until the
/// keyboard moves the new pane's cursor.
#[gpui_kit::test]
fn a_keyboard_pane_switch_leaves_no_ring_until_the_cursor_moves(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |s| {
        s.view_mode = "details".into();
        s.folder_peek = false;
    });
    run(cx, &fx, CommandId::SplitRight);
    cx.update_window(fx.handle, |_, w, cx| w.press("down", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(
        find(cx, &fx, "focus-ring").is_some(),
        "the keys lit the new pane's row"
    );
    let before = fx.ws.read_with(cx, |ws, _| ws.workspace().active_pane());
    for (switch, label) in [
        (CommandId::FocusPaneLeft, "focus left"),
        (CommandId::FocusNextPane, "focus next"),
    ] {
        run(cx, &fx, switch);
        assert_ne!(
            fx.ws.read_with(cx, |ws, _| ws.workspace().active_pane()),
            before,
            "{label}: switched"
        );
        assert!(
            find(cx, &fx, "focus-ring").is_none(),
            "{label}: no row of either pane draws the ring"
        );
        cx.update_window(fx.handle, |_, w, cx| w.press("down", cx))
            .unwrap();
        settle(cx, &fx);
        assert!(
            find(cx, &fx, "focus-ring").is_some(),
            "{label}: the keyboard moving the cursor brings it back"
        );
        if label == "focus left" {
            run(cx, &fx, CommandId::FocusPaneRight);
            cx.update_window(fx.handle, |_, w, cx| w.press("down", cx))
                .unwrap();
            settle(cx, &fx);
        }
    }
}

/// A bare `ui::frac_rows` column of mixed heights, every row built.
struct FracColumn {
    tk: Tokens,
    rows: explorer_gpui::domain::row_window::Rows,
}

impl gpui_kit::Render for FracColumn {
    fn render(
        &mut self,
        _: &mut gpui_kit::Window,
        _: &mut gpui_kit::Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        use gpui_kit::{
            InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _,
            TestSupportExt as _,
        };
        gpui_kit::div().size_full().child(ui::frac_rows::column(
            &self.rows,
            0..self.rows.len(),
            &self.tk,
            |k, height| {
                gpui_kit::div()
                    .id(("frac-row", k))
                    .test_support()
                    .w_full()
                    .flex_none()
                    .h(height)
                    .into_any_element()
            },
        ))
    }
}

/// `frac_rows` (batch FRAC review): every row edge sits within half a
/// device pixel of WebKit's fractional position, to the end of a long
/// column, at zooms whose column total is not a whole pixel. The column's
/// height rounds to the device grid; its rows must not scale with it.
#[gpui_kit::test]
fn fractional_rows_hold_their_css_edges_to_the_end_of_a_long_column(cx: &mut TestAppContext) {
    let heights: Vec<f32> = (0..400)
        .map(|i| [22., 26., 29.5, 45., 61.][i % 5])
        .collect();
    // Plain divs with their own tokens: no app state (and no platform
    // threads) needed.
    for zoom in [110f32, 133., 175.] {
        let scale = zoom / 100.;
        let rows = explorer_gpui::domain::row_window::Rows::new(&heights);
        let total = rows.total();
        let handle = cx.update(|cx| {
            let tk = Tokens {
                t: explorer_gpui::domain::theme::DARK,
                scale,
                icon_pack: explorer_gpui::domain::file_icons::IconPack::Material,
                bevel: None,
            };
            let opts = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Default::default(),
                    size: size(px(600.), px(total * scale + 100.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(opts, cx, |_, cx| {
                cx.new(|_| FracColumn {
                    tk,
                    rows: explorer_gpui::domain::row_window::Rows::new(&heights),
                })
            })
            .expect("window")
            .0
        });
        let edges: Vec<(f32, f32)> = cx
            .update_window(handle, |_, w, cx| {
                w.render_frame(cx);
                (0..heights.len())
                    .map(|k| {
                        let b = w
                            .find(ElementId::NamedInteger("frac-row".into(), k as u64))
                            .bounds();
                        (f32::from(b.top()), f32::from(b.bottom()))
                    })
                    .collect()
            })
            .unwrap();
        for (k, (top, bottom)) in edges.iter().enumerate() {
            let (want_top, want_bottom) = (rows.top(k) * scale, rows.bottom(k) * scale);
            assert!(
                (top - want_top).abs() < 0.5 && (bottom - want_bottom).abs() < 0.5,
                "{zoom}%: row {k} spans {top}..{bottom}, CSS {want_top}..{want_bottom} \
                 (column {} px)",
                total * scale
            );
        }
    }
}

/// The picker's highlighted row.
fn picker_selected(cx: &mut TestAppContext, fx: &Fixture) -> usize {
    cx.read_entity(&fx.ws, |ws, cx| {
        ws.picker().expect("picker open").read(cx).selected
    })
}

fn press(cx: &mut TestAppContext, fx: &Fixture, key: &str) {
    cx.update_window(fx.handle, |_, w, cx| w.press(key, cx))
        .unwrap();
    settle(cx, fx);
}

/// The texts drawn inside element `id`.
fn texts_of(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> Vec<String> {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible() && t.path().contains(&id))
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

/// A point `dx` right of the left edge of row `b`, `dy` below its centre.
fn in_row(b: Bounds<Pixels>, dx: f32, dy: f32) -> Point<Pixels> {
    point(b.left() + px(dx), b.center().y + px(dy))
}

/// PQO-R1 (`CommandPalette.svelte:52-86`, `commands.svelte.ts`
/// `trackCommandUsage`/`getCommandsByFrecency`): a command run by its key
/// or from the palette records its use; the empty palette then lists the
/// commands by frecency, best first, before the rest in registry order,
/// and the debug block shows `frec:`; a typed query adds the capped bonus.
#[gpui_kit::test]
fn the_empty_palette_lists_used_commands_by_frecency(cx: &mut TestAppContext) {
    let fx = capture_fixture(cx, |s| s.quick_open_debug = true);
    // A fresh history: registry order, every row 0. Opening the palette is
    // a use, but the palette never lists itself (PX6-N1).
    run(cx, &fx, CommandId::CommandPalette);
    let fresh = picker_labels(cx, &fx);
    press(cx, &fx, "escape");
    assert_eq!(fresh[0], "Open Recycle Bin", "{fresh:?}");
    // Toggle Hidden Files twice (by its key and from the palette), Toggle
    // Git Status Indicators once.
    run(cx, &fx, CommandId::ToggleHidden);
    run(cx, &fx, CommandId::CommandPalette);
    cx.simulate_input(fx.handle, "toggle hidden files");
    settle(cx, &fx);
    assert_eq!(picker_labels(cx, &fx)[0], "Toggle Hidden Files");
    press(cx, &fx, "enter");
    run(cx, &fx, CommandId::ToggleGitStatus);
    run(cx, &fx, CommandId::CommandPalette);
    let labels = picker_labels(cx, &fx);
    // Toggle Hidden Files has two uses now, Toggle Git Status one; each a
    // moment ago, so ~1 point each. Command Palette has three, unlisted.
    assert_eq!(
        labels[..2],
        ["Toggle Hidden Files", "Toggle Git Status Indicators"],
        "{labels:?}"
    );
    assert_eq!(uses(cx, CommandId::CommandPalette), 3);
    let texts = |cx: &mut TestAppContext, ix: usize| -> Vec<String> {
        debug_lines(cx, &fx, format!("palette-debug-{ix}"))
            .into_iter()
            .map(|(t, _)| t)
            .collect()
    };
    assert_eq!(texts(cx, 0), ["200", "frec:200"]);
    assert_eq!(texts(cx, 1), ["100", "frec:100"]);
    assert_eq!(texts(cx, 2), ["0"]);
    // The rest keep registry order after them.
    let rest: Vec<&String> = fresh.iter().filter(|l| !labels[..2].contains(l)).collect();
    assert_eq!(labels[2..].iter().collect::<Vec<_>>(), rest);
    // A query adds `commandFrecencyPoints`: two uses are 20.
    cx.simulate_input(fx.handle, "hidden");
    settle(cx, &fx);
    let row = picker_labels(cx, &fx)
        .iter()
        .position(|l| l == "Toggle Hidden Files")
        .expect("listed");
    let lines = texts(cx, row);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(lines[2], "frec:20");
    let total: u32 = lines[0].parse().unwrap();
    assert_eq!(lines[1], format!("fuzzy:{}", total - 20));
    press(cx, &fx, "escape");
}

/// PX6-N1: `general.openQuickOpen` and `general.openCommandPalette` are
/// `hidden: true` (`general-commands.ts:472`, `:483`), and both the empty
/// list (`getCommandsByFrecency`, `commands.svelte.ts:106-118`) and a query
/// (`getAvailableCommands`, `:166-170`) skip hidden commands. Their keys
/// still record a use (`executeCommand` does not look at `hidden`), but
/// the palette never shows either row, however often they run.
#[gpui_kit::test]
fn the_palette_never_lists_itself_or_quick_open(cx: &mut TestAppContext) {
    let fx = capture_fixture(cx, |_| {});
    let palette = key_of(cx, CommandId::CommandPalette);
    let quick_open = key_of(cx, CommandId::QuickOpen);
    for _ in 0..3 {
        cx.simulate_keystrokes(fx.handle, &quick_open);
        settle(cx, &fx);
        press(cx, &fx, "escape");
    }
    cx.simulate_keystrokes(fx.handle, &palette);
    settle(cx, &fx);
    assert_eq!(uses(cx, CommandId::CommandPalette), 1, "its key is a use");
    assert_eq!(uses(cx, CommandId::QuickOpen), 3, "its key is a use");
    let labels = picker_labels(cx, &fx);
    assert_eq!(labels[0], "Open Recycle Bin", "{labels:?}");
    for query in ["", "command palette", "quick open", "ctrl+shift+p"] {
        cx.simulate_input(fx.handle, query);
        settle(cx, &fx);
        let labels = picker_labels(cx, &fx);
        for hidden in ["Command Palette", "Quick Open"] {
            assert!(
                !labels.iter().any(|l| l == hidden),
                "{query:?} lists {hidden}: {labels:?}"
            );
        }
        cx.update_window(fx.handle, |_, w, cx| {
            for _ in 0..query.len() {
                w.press("backspace", cx);
            }
        })
        .unwrap();
        settle(cx, &fx);
    }
    press(cx, &fx, "escape");
}

/// The command uses recorded for `id` (its access count).
fn uses(cx: &mut TestAppContext, id: CommandId) -> usize {
    let key = explorer_gpui::domain::commands::spec(id).key;
    cx.read(|cx| {
        AppState::get(cx)
            .store
            .command_frecency
            .iter()
            .find(|e| e.id == key)
            .map_or(0, |e| e.accesses.len())
    })
}

/// `id`'s key, as the keymap has it now.
fn key_of(cx: &mut TestAppContext, id: CommandId) -> String {
    cx.read(|cx| {
        explorer_gpui::domain::keybindings::effective(&AppState::get(cx).store.keybindings, id)
            .expect("bound")
    })
}

/// The open file menu's row `label`, clicked.
fn menu_click(cx: &mut TestAppContext, fx: &Fixture, label: &str) {
    let want = ElementId::from(SharedString::from("popup-menu"));
    let ix = cx
        .update_window(fx.handle, |_, w, _| {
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
        })
        .unwrap();
    cx.update_window(fx.handle, |_, w, cx| w.within("popup-menu").click(ix, cx))
        .unwrap();
    settle(cx, fx);
}

/// PICK2 review: `executeCommand` (`commands.svelte.ts:173-194`) is the
/// only place the WebView records a use, after the handler ran, and only
/// the window's keys (`window-keyboard.ts:87`, `:129`) and the palette
/// (`CommandPalette.svelte:141`) call it.
/// - A context menu's Rename, ten times, is no use: Rename does not rise in
///   the empty palette.
/// - Its key and the palette's row each are one.
/// - A refused run is none: a key whose command is unavailable (Go Back
///   with no history), a key the rename box keeps (an exclusive field),
///   and a window key while Quick Open is open (`admitsCommandDestination`
///   refuses every command while a window modal is open).
#[gpui_kit::test]
fn only_a_key_or_the_palette_records_a_command_use(cx: &mut TestAppContext) {
    let fx = capture_fixture(cx, |_| {});
    let root = cx.read_entity(&fx.ws, |ws, cx| {
        ws.active_pane().read(cx).state.path().to_string()
    });
    let entry = SharedString::from(format!(
        "entry-{}",
        explorer_gpui::domain::paths::join(&root, "notes.md")
    ));
    for _ in 0..10 {
        cx.update_window(fx.handle, |_, w, cx| w.right_click(entry.clone(), cx))
            .unwrap();
        settle(cx, &fx);
        menu_click(cx, &fx, "Rename");
        assert!(
            cx.read_entity(&fx.ws, |ws, _| ws.active_pane().clone())
                .read_with(cx, |p, _| p.state.edit.is_some()),
            "the menu started a rename"
        );
        press(cx, &fx, "escape");
    }
    assert_eq!(uses(cx, CommandId::Rename), 0, "menu runs are no use");
    let palette = key_of(cx, CommandId::CommandPalette);
    cx.simulate_keystrokes(fx.handle, &palette);
    settle(cx, &fx);
    assert_eq!(uses(cx, CommandId::CommandPalette), 1, "its key is a use");
    let labels = picker_labels(cx, &fx);
    assert_eq!(labels[0], "Open Recycle Bin", "{labels:?}");
    assert!(
        !labels.contains(&"Command Palette".to_string()),
        "{labels:?}"
    );
    press(cx, &fx, "escape");

    // Rename by its key, then from the palette: two uses.
    let rename = key_of(cx, CommandId::Rename);
    cx.simulate_keystrokes(fx.handle, &rename);
    settle(cx, &fx);
    assert_eq!(uses(cx, CommandId::Rename), 1, "its key is a use");
    // The rename box keeps the palette's key: not run, no use.
    cx.simulate_keystrokes(fx.handle, &palette);
    settle(cx, &fx);
    assert!(cx.read_entity(&fx.ws, |ws, _| ws.picker().is_none()));
    assert_eq!(uses(cx, CommandId::CommandPalette), 1, "kept by the field");
    press(cx, &fx, "escape");
    cx.simulate_keystrokes(fx.handle, &palette);
    settle(cx, &fx);
    cx.simulate_input(fx.handle, "rename");
    settle(cx, &fx);
    assert_eq!(picker_labels(cx, &fx)[0], "Rename");
    press(cx, &fx, "enter");
    assert_eq!(uses(cx, CommandId::Rename), 2, "the palette's row is a use");
    press(cx, &fx, "escape");

    // Go Back with no history: unavailable, so no use.
    let back = key_of(cx, CommandId::GoBack);
    cx.simulate_keystrokes(fx.handle, &back);
    settle(cx, &fx);
    assert_eq!(uses(cx, CommandId::GoBack), 0, "refused: unavailable");

    // A window key while Quick Open is open is refused.
    let before = uses(cx, CommandId::CommandPalette);
    let quick_open = key_of(cx, CommandId::QuickOpen);
    cx.simulate_keystrokes(fx.handle, &quick_open);
    settle(cx, &fx);
    assert_eq!(uses(cx, CommandId::QuickOpen), 1);
    cx.simulate_keystrokes(fx.handle, &palette);
    settle(cx, &fx);
    assert_eq!(
        uses(cx, CommandId::CommandPalette),
        before,
        "refused: Quick Open is a window modal"
    );
    press(cx, &fx, "escape");
}

/// PX6-N2, the parity scene `palette-toggles`: "toggle" scores every
/// "Toggle ..." label alike (`scoreCommand`, 150 + 30), so the rows keep
/// the WebView's registry order (`registerAllCommands`); the WebView's
/// list holds "Toggle Files Sidebar (Bookmarks & Recent)"
/// (`view-commands.ts:182-195`); and a fresh profile shows the new default
/// chords, as the WebView's fresh profile does.
#[gpui_kit::test]
fn the_toggle_query_lists_the_webviews_rows_in_its_order(cx: &mut TestAppContext) {
    let fx = capture_fixture(cx, |_| {});
    run(cx, &fx, CommandId::CommandPalette);
    cx.simulate_input(fx.handle, "toggle");
    settle(cx, &fx);
    let labels = picker_labels(cx, &fx);
    // The WebView's first rows for "toggle", from its registry.
    assert_eq!(
        labels[..10],
        [
            "Toggle Miller Columns",
            "Toggle Source Control Panel",
            "Toggle Files Sidebar (Bookmarks & Recent)",
            "Toggle Dark/Light Theme",
            "Toggle Terminal",
            "Toggle Floating Islands Layout",
            "Toggle Sidebar",
            "Toggle Hidden Files",
            "Toggle Window Controls",
            "Toggle Address Bar",
        ],
        "{labels:?}"
    );
    let chips = |cx: &mut TestAppContext, ix: usize| texts_of(cx, &fx, ("picker-item", ix));
    for (ix, chord) in [(0, "Ctrl+Shift+E"), (1, "Ctrl+Shift+G"), (6, "Ctrl+B")] {
        let texts = chips(cx, ix);
        assert!(texts.iter().any(|t| t == chord), "row {ix}: {texts:?}");
        assert!(
            !texts.iter().any(|t| t.contains("then")),
            "row {ix}: {texts:?}"
        );
    }
    // The Files Sidebar row has no chord and no badge, and runs as the
    // sidebar toggle: the WebView's only sidebar view is Files.
    assert!(texts_of(cx, &fx, ("palette-toggle", 2usize)).is_empty());
    let shown = |cx: &mut TestAppContext| cx.read(|cx| AppState::get(cx).settings.show_sidebar);
    let before = shown(cx);
    for _ in 0..2 {
        press(cx, &fx, "down");
    }
    press(cx, &fx, "enter");
    assert_eq!(shown(cx), !before, "ran Toggle Files Sidebar");
}

/// PQO-R2 (`CommandPalette.svelte:208-211`): a toggle's row shows ON or
/// OFF after its label, as its setting is now; other rows show none. The
/// state is a small switch (#2567).
#[gpui_kit::test]
fn palette_toggles_show_their_state_as_a_switch(cx: &mut TestAppContext) {
    let fx = capture_fixture(cx, |s| {
        s.show_hidden = false;
        s.show_status_bar = true;
    });
    let badge = |cx: &mut TestAppContext, ix: usize| texts_of(cx, &fx, ("palette-toggle", ix));
    run(cx, &fx, CommandId::CommandPalette);
    for (query, label, want) in [
        ("toggle hidden files", "Toggle Hidden Files", "off"),
        ("toggle status bar", "Toggle Status Bar", "on"),
    ] {
        cx.simulate_input(fx.handle, query);
        settle(cx, &fx);
        assert_eq!(picker_labels(cx, &fx)[0], label);
        assert_eq!(badge(cx, 0), [want], "{label}");
        // The badge sits after the label, inside the row.
        let row = picker_boxes(cx, &fx, 1).rows[0];
        let pill = find(cx, &fx, ("palette-toggle", 0usize)).expect("badge");
        assert!(row.contains(&pill.center()), "{pill:?} in {row:?}");
        cx.update_window(fx.handle, |_, w, cx| w.press("ctrl-a", cx))
            .unwrap();
        cx.update_window(fx.handle, |_, w, cx| w.press("backspace", cx))
            .unwrap();
        settle(cx, &fx);
    }
    // Running a toggle flips the badge the next time.
    cx.simulate_input(fx.handle, "toggle hidden files");
    settle(cx, &fx);
    press(cx, &fx, "enter");
    run(cx, &fx, CommandId::CommandPalette);
    cx.simulate_input(fx.handle, "toggle hidden files");
    settle(cx, &fx);
    assert_eq!(badge(cx, 0), ["on"]);
    // A plain command has none.
    cx.update_window(fx.handle, |_, w, cx| w.press("ctrl-a", cx))
        .unwrap();
    cx.simulate_input(fx.handle, "zoom in");
    settle(cx, &fx);
    assert_eq!(picker_labels(cx, &fx)[0], "Zoom In");
    assert!(badge(cx, 0).is_empty());
    press(cx, &fx, "escape");
}

/// PQO-R4 (`CommandPalette.svelte:204`, `use-pointer-intent.svelte.ts`;
/// scar `A:072`, `9482140ed`, `55913e428`): entering a row selects it only
/// once the pointer has moved past the 6px dead zone after the 150ms grace;
/// the pointer resting where the palette opened, drift, and rows the
/// keyboard scrolls under a still pointer never take the highlight.
#[gpui_kit::test]
fn palette_hover_selects_only_after_a_deliberate_move(cx: &mut TestAppContext) {
    let fx = capture_fixture(cx, |_| {});
    run(cx, &fx, CommandId::CommandPalette);
    let rows = picker_boxes(cx, &fx, 6).rows;
    assert_eq!(picker_selected(cx, &fx), 0);
    // Within the grace period: the pointer arrives over row 3 and moves a
    // long way inside it, then into row 4. Nothing is selected.
    mouse_move(cx, &fx, in_row(rows[3], 40., 0.), false);
    mouse_move(cx, &fx, in_row(rows[3], 140., 0.), false);
    mouse_move(cx, &fx, in_row(rows[4], 140., 0.), false);
    assert_eq!(picker_selected(cx, &fx), 0, "moves in the grace period");
    cx.executor().advance_clock(Duration::from_millis(200));
    // Drift of 3px: no selection, though the pointer re-enters row 3.
    mouse_move(cx, &fx, in_row(rows[4], 143., 0.), false);
    mouse_move(cx, &fx, in_row(rows[4], 140., -2.), false);
    assert_eq!(picker_selected(cx, &fx), 0, "drift");
    // A deliberate move inside row 4, then into row 3: row 3.
    mouse_move(cx, &fx, in_row(rows[4], 160., 0.), false);
    assert_eq!(picker_selected(cx, &fx), 0, "no row entered yet");
    mouse_move(cx, &fx, in_row(rows[3], 160., 0.), false);
    assert_eq!(picker_selected(cx, &fx), 3, "entered after a real move");
    // The keyboard moves the highlight; drift over row 3 leaves it.
    press(cx, &fx, "down");
    assert_eq!(picker_selected(cx, &fx), 4);
    mouse_move(cx, &fx, in_row(rows[3], 163., 0.), false);
    mouse_move(cx, &fx, in_row(rows[2], 163., 0.), false);
    assert_eq!(
        picker_selected(cx, &fx),
        4,
        "the first move after a key re-anchors"
    );
    mouse_move(cx, &fx, in_row(rows[2], 190., 0.), false);
    mouse_move(cx, &fx, in_row(rows[1], 190., 0.), false);
    assert_eq!(picker_selected(cx, &fx), 1);
    // Up from the first row wraps to the last and scrolls the list: the
    // rows now under the still pointer do not take the highlight.
    press(cx, &fx, "up");
    press(cx, &fx, "up");
    let last = picker_labels(cx, &fx).len() - 1;
    assert_eq!(picker_selected(cx, &fx), last);
    mouse_move(cx, &fx, in_row(rows[1], 192., 0.), false);
    assert_eq!(picker_selected(cx, &fx), last, "scrolled under the pointer");
    press(cx, &fx, "escape");
}

/// PQO-R4 on windowed rows (`ui::frac_rows`): after a wheel scroll half way
/// down a 2,000-row palette, the rows built for the new view select under
/// the pointer by their own index.
#[gpui_kit::test]
fn palette_hover_selects_windowed_rows_after_a_scroll(cx: &mut TestAppContext) {
    let fx = capture_fixture(cx, |_| {});
    let (_, total) = long_palette(cx, &fx, 2000);
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.update_window(fx.handle, |_, w, cx| {
        w.scroll(
            "picker-scroll",
            gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-1000.0 * 38.0))),
            cx,
        )
    })
    .unwrap();
    settle(cx, &fx);
    let list = get(cx, &fx, "picker-list");
    let built = built_rows(cx, &fx, total);
    let in_view: Vec<(usize, Bounds<Pixels>)> = built
        .into_iter()
        .filter(|(_, b)| b.top() >= list.top() && b.bottom() <= list.bottom())
        .collect();
    let (a, ra) = in_view[2];
    let (b, rb) = in_view[4];
    assert!(a > 900, "scrolled: row {a} in view");
    mouse_move(cx, &fx, in_row(ra, 40., 0.), false);
    mouse_move(cx, &fx, in_row(ra, 80., 0.), false);
    mouse_move(cx, &fx, in_row(rb, 80., 0.), false);
    assert_eq!(picker_selected(cx, &fx), b);
    mouse_move(cx, &fx, in_row(ra, 80., 0.), false);
    assert_eq!(picker_selected(cx, &fx), a);
    press(cx, &fx, "escape");
}

/// PQO-R4 (`QuickOpen.svelte:150-155`, `handleRowMouseMove`): a
/// deliberate move over a Quick Open row selects it, a still or drifting
/// pointer does not, and neither keyboard navigation nor typing (new
/// results under the pointer) gives the highlight to the row under it.
#[gpui_kit::test]
fn quick_open_hover_selects_on_a_deliberate_move_only(cx: &mut TestAppContext) {
    let fx = capture_fixture(cx, |_| {});
    run(cx, &fx, CommandId::QuickOpen);
    cx.simulate_input(fx.handle, "o");
    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, &fx);
    let rows = picker_boxes(cx, &fx, 4).rows;
    assert!(rows.len() >= 3, "rows for \"o\": {rows:?}");
    assert_eq!(picker_selected(cx, &fx), 0);
    // The pointer comes to rest over row 2 and drifts: nothing.
    mouse_move(cx, &fx, in_row(rows[2], 40., 0.), false);
    mouse_move(cx, &fx, in_row(rows[2], 43., 2.), false);
    assert_eq!(picker_selected(cx, &fx), 0, "drift");
    // A real move inside the row selects it (mousemove, not enter).
    mouse_move(cx, &fx, in_row(rows[2], 60., 0.), false);
    assert_eq!(picker_selected(cx, &fx), 2);
    // Up: row 1; drift over row 2 leaves it there.
    press(cx, &fx, "up");
    assert_eq!(picker_selected(cx, &fx), 1);
    mouse_move(cx, &fx, in_row(rows[2], 63., 0.), false);
    assert_eq!(picker_selected(cx, &fx), 1, "drift after a key");
    // Typing re-ranks under the pointer: the highlight goes to the top.
    cx.simulate_input(fx.handle, "t");
    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, &fx);
    let rows = picker_boxes(cx, &fx, 4).rows;
    assert!(rows.len() >= 3, "rows for \"ot\": {rows:?}");
    assert_eq!(picker_selected(cx, &fx), 0);
    mouse_move(cx, &fx, in_row(rows[2], 65., 0.), false);
    assert_eq!(picker_selected(cx, &fx), 0, "drift after new results");
    mouse_move(cx, &fx, in_row(rows[2], 90., 0.), false);
    assert_eq!(picker_selected(cx, &fx), 2);
    press(cx, &fx, "escape");
}

/// PX4-N1 (`QuickOpen.svelte:336-372`): with nothing typed the rows stand
/// under "Recent" and never show a score block, debug on or off; a typed
/// query's rows do.
#[gpui_kit::test]
fn quick_open_recent_rows_stand_under_recent_without_scores(cx: &mut TestAppContext) {
    let fx = capture_fixture(cx, |s| s.quick_open_debug = true);
    let root = cx.read_entity(&fx.ws, |ws, cx| {
        ws.active_pane().read(cx).state.path().to_string()
    });
    cx.update(|cx| {
        AppState::update_store(cx, |s| {
            s.add_recent(
                &explorer_gpui::domain::paths::join(&root, "notes.md"),
                false,
            );
            s.add_recent(
                &explorer_gpui::domain::paths::join(&root, "Documents"),
                true,
            );
        })
    });
    run(cx, &fx, CommandId::QuickOpen);
    let n = picker_labels(cx, &fx).len();
    assert!(n >= 2, "recent rows: {:?}", picker_labels(cx, &fx));
    for ix in 0..n {
        assert!(
            find(
                cx,
                &fx,
                SharedString::from(format!("quick-open-debug-{ix}"))
            )
            .is_none(),
            "row {ix} has no score block"
        );
    }
    assert!(texts_of(cx, &fx, "picker").contains(&"Recent".to_string()));
    let b = picker_boxes(cx, &fx, n);
    for row in &b.rows {
        assert!(close(row.size.height, 38.0, 0.75), "{row:?}");
    }
    cx.simulate_input(fx.handle, "notes");
    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, &fx);
    assert!(find(cx, &fx, SharedString::from("quick-open-debug-0")).is_some());
    assert!(!texts_of(cx, &fx, "picker").contains(&"Recent".to_string()));
    press(cx, &fx, "escape");
}

/// KEYS-R2 (`general-commands.ts` `recent.clearHistory`) and PQO-R3
/// (`QuickOpen.svelte:374-376`): "Clear Recent Files" empties Quick Open's
/// recent list; Quick Open then prompts with the `.no-results.hint` text,
/// drawn in `--text-tertiary`, and the command is no longer offered.
#[gpui_kit::test]
fn clear_recent_files_empties_quick_open_and_shows_the_hint(cx: &mut TestAppContext) {
    let fx = capture_fixture(cx, |_| {});
    let empty_paint = |cx: &mut TestAppContext| {
        cx.read_entity(&fx.ws, |ws, cx| {
            ws.picker().expect("open").read(cx).empty_paint(cx)
        })
    };
    let t = tokens(cx);
    assert!(!same(c(t.text_tertiary), c(t.text_secondary)));
    let root = cx.read_entity(&fx.ws, |ws, cx| {
        ws.active_pane().read(cx).state.path().to_string()
    });
    cx.update(|cx| {
        AppState::update_store(cx, |s| {
            s.add_recent(
                &explorer_gpui::domain::paths::join(&root, "notes.md"),
                false,
            )
        })
    });
    run(cx, &fx, CommandId::QuickOpen);
    assert!(!picker_labels(cx, &fx).is_empty());
    press(cx, &fx, "escape");
    run(cx, &fx, CommandId::CommandPalette);
    cx.simulate_input(fx.handle, "clear recent files");
    settle(cx, &fx);
    assert_eq!(picker_labels(cx, &fx)[0], "Clear Recent Files");
    press(cx, &fx, "enter");
    assert!(cx.read(|cx| AppState::get(cx).store.recent.is_empty()));
    run(cx, &fx, CommandId::QuickOpen);
    assert!(picker_labels(cx, &fx).is_empty());
    let hint = "Start typing to search files...";
    assert_eq!(texts_of(cx, &fx, "picker-empty"), [hint]);
    let (text, colour) = empty_paint(cx).expect("drawn");
    assert_eq!(text, hint);
    assert!(same(colour, c(t.text_tertiary)), "the hint: {colour:?}");
    // A settled query with no match is a result, in the secondary colour.
    cx.simulate_input(fx.handle, "zqxjvk");
    cx.executor().advance_clock(Duration::from_secs(1));
    await_quick_open(cx, &fx);
    let none = "No matching files found";
    assert_eq!(texts_of(cx, &fx, "picker-empty"), [none]);
    let (text, colour) = empty_paint(cx).expect("drawn");
    assert_eq!(text, none);
    assert!(same(colour, c(t.text_secondary)), "the result: {colour:?}");
    press(cx, &fx, "escape");
    // Nothing to clear: the palette does not offer it.
    run(cx, &fx, CommandId::CommandPalette);
    cx.simulate_input(fx.handle, "clear recent files");
    settle(cx, &fx);
    assert!(!picker_labels(cx, &fx).contains(&"Clear Recent Files".to_string()));
    press(cx, &fx, "escape");
}

/// `PS-2`: page text takes the body's `letter-spacing: -0.01em` (14px:
/// -0.14px a glyph, whatever the text's own size, `+page.svelte`), and a
/// rule of a component's own replaces it (a `<button>`'s `normal`, such as the
/// cheatsheet's button). Each text is as
/// wide as the text system lays it out with that spacing, at 200% where a
/// line's spacing is several pixels.
#[gpui_kit::test]
fn text_takes_the_webviews_letter_spacing(cx: &mut TestAppContext) {
    let fx = capture_fixture(cx, |s| s.quick_open_debug = true);
    let zoom = 2.0f32;
    set_zoom(cx, &fx, 200);
    let shaped = |cx: &mut TestAppContext,
                  text: &str,
                  family: SharedString,
                  size: f32,
                  weight: gpui_kit::FontWeight,
                  spacing: f32| {
        let text = text.to_string();
        cx.update_window(fx.handle, move |_, w, _| {
            let mut font = gpui_kit::font(family);
            font.weight = weight;
            let run = gpui_kit::TextRun {
                len: text.len(),
                font,
                color: gpui_kit::black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            f32::from(
                w.text_system()
                    .layout_line_with_spacing(&text, px(size), &[run], None, px(spacing))
                    .width,
            )
        })
        .unwrap()
    };
    let normal = gpui_kit::FontWeight::NORMAL;
    // Quick Open's debug lines: monospace 9px text under the body.
    run(cx, &fx, CommandId::QuickOpen);
    cx.simulate_input(fx.handle, "o");
    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, &fx);
    let mono = cx.update(|cx| explorer_gpui::ui::theme::css_monospace(cx));
    let lines = debug_lines(cx, &fx, "quick-open-debug-0".into());
    let (text, bounds) = lines
        .iter()
        .find(|(t, _)| t.starts_with("fuzzy:"))
        .expect("a fuzzy line")
        .clone();
    let body = shaped(cx, &text, mono.clone(), 9. * zoom, normal, -0.14 * zoom);
    let plain = shaped(cx, &text, mono, 9. * zoom, normal, 0.);
    let got = f32::from(bounds.size.width);
    assert!(plain - body > 1.5, "{text:?}: the spacing is measurable");
    assert!(
        (got - body).abs() <= 1.0,
        "{text:?}: {got}px, the body's tracking gives {body} (none: {plain})"
    );
    press(cx, &fx, "escape");
    // The cheatsheet's button has none of the body's.
    run(cx, &fx, CommandId::ShortcutCheatsheet);
    let link = "Edit Keyboard Shortcuts";
    let width = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|t| t.text() == link)
                .map(|t| f32::from(t.bounds().size.width))
        })
        .unwrap()
        .expect("the link");
    let ui = SharedString::from(explorer_gpui::ui::theme::UI_FONT);
    let medium = gpui_kit::FontWeight::MEDIUM;
    let own = shaped(cx, link, ui.clone(), 13. * zoom, medium, 0.);
    let body = shaped(cx, link, ui, 13. * zoom, medium, -0.14 * zoom);
    assert!(own - body > 2.0);
    assert!(
        (width - own).abs() <= 1.0,
        "{link:?} is {width}px; untracked it is {own} (the body's: {body})"
    );
}

/// `ExplorerPane.svelte:490`: clicking a hovered inactive split pane rises
/// from its hover opacity (0.9), as a CSS transition starts from the
/// computed value; it never dips back to the resting 0.7 first.
#[gpui_kit::test]
fn clicking_a_hovered_inactive_pane_does_not_dip(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |s| s.dim_unfocused_panes = true);
    run(cx, &fx, CommandId::SplitRight);
    cx.update(|cx| cx.set_reduce_motion(false));
    let fills = |cx: &mut TestAppContext, ms: u64| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        cx.update_window(fx.handle, |_, w, cx| {
            w.render_frame(cx);
            let scale = w.scale_factor();
            let quads = w.painted_quads();
            ["pane-frame-1", "pane-frame-2"].map(|id| {
                let own = w.find(id).bounds();
                quads
                    .iter()
                    .find(|q| {
                        (q.bounds.origin.x.0 / scale - f32::from(own.origin.x)).abs() < 0.5
                            && (q.bounds.origin.y.0 / scale - f32::from(own.origin.y)).abs() < 0.5
                            && (q.bounds.size.width.0 / scale - f32::from(own.size.width)).abs()
                                < 0.5
                    })
                    .and_then(|q| q.background.as_solid())
                    .map(|c| c.a)
                    .expect("the pane's own fill")
            })
        })
        .unwrap()
    };
    let [_, active] = fills(cx, 0);
    cx.update_window(fx.handle, |_, w, cx| w.hover("pane-frame-1", cx))
        .unwrap();
    settle(cx, &fx);
    let [hovered, _] = fills(cx, 0);
    cx.update_window(fx.handle, |_, w, cx| w.click("pane-frame-1", cx))
        .unwrap();
    settle(cx, &fx);
    let seq: Vec<f32> = [0u64, 16, 16, 16, 16, 100]
        .into_iter()
        .map(|ms| fills(cx, ms)[0] / active)
        .collect();
    assert!(
        seq.iter().all(|a| *a >= hovered / active - 0.01),
        "dipped below hover opacity {:.3}: {seq:?}",
        hovered / active
    );
}

/// `StatusBar.svelte`: the counts' details are `.status-detail` spans in
/// `--text-tertiary`, also inside the accent `.selected-info` (PIX-2(m):
/// the WebView paints "(1 byte)" grey). Each detail runs on from its head
/// on the same line, as the inline spans do.
#[gpui_kit::test]
fn status_bar_details_take_the_tertiary_colour_beside_their_head(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |s| s.view_mode = "details".into());
    let notes = entry_id(cx, &fx, "notes.md");
    cx.update_window(fx.handle, |_, w, cx| w.click(notes, cx))
        .unwrap();
    settle(cx, &fx);
    let t = tokens(cx);
    let bar = get(cx, &fx, "status-bar");
    let texts = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| t.visible() && bar.contains(&t.bounds().center()))
                .map(|t| (t.text().to_string(), t.color(), t.bounds()))
                .collect::<Vec<_>>()
        })
        .unwrap();
    let get_text = |want: &str| {
        texts
            .iter()
            .find(|(s, ..)| s == want)
            .cloned()
            .unwrap_or_else(|| panic!("{want:?} in {texts:?}"))
    };
    let (_, items, items_at) = get_text("5 items");
    let (_, split, split_at) = get_text(" (2 folders, 3 files) \u{2014} 3 bytes");
    let (_, chosen, chosen_at) = get_text("1 selected");
    let (_, size, size_at) = get_text(" (1 byte)");
    assert_eq!(items, c(t.text_secondary), "`.status-bar` text");
    assert_eq!(split, c(t.text_tertiary), "listing details");
    assert_eq!(chosen, c(t.accent), "`.selected-info`");
    assert_eq!(size, c(t.text_tertiary), "selected size is a detail");
    for ((head, detail), what) in [
        ((items_at, split_at), "listing"),
        ((chosen_at, size_at), "selection"),
    ] {
        assert!(
            (f32::from(detail.left()) - f32::from(head.right())).abs() <= 0.5
                && (f32::from(detail.top()) - f32::from(head.top())).abs() <= 0.5,
            "{what}: the detail runs on from its head: {head:?} {detail:?}"
        );
    }
}

/// LB:resize-handle: the Preview and Terminal handles wait the same 250ms
/// as the sidebar's before their accent bar grows, and drop it at once.
#[gpui_kit::test]
fn the_preview_and_terminal_handles_light_after_the_hover_delay(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |_| {});
    let t = tokens(cx);
    run(cx, &fx, CommandId::TogglePreviewPane);
    run(cx, &fx, CommandId::ToggleTerminal);
    for id in ["preview-resize", "terminal-resize"] {
        let band = get(cx, &fx, id);
        mouse_move(cx, &fx, point(px(1.), px(1.)), false);
        assert!(
            !paints_in(cx, fx.handle, band, c(t.accent)),
            "{id}: at rest"
        );
        mouse_move(cx, &fx, band.center(), false);
        assert!(
            !paints_in(cx, fx.handle, band, c(t.accent)),
            "{id}: not before the delay"
        );
        cx.executor().advance_clock(Duration::from_millis(300));
        settle(cx, &fx);
        assert!(
            paints_in(cx, fx.handle, band, c(t.accent)),
            "{id}: lit after the delay"
        );
        mouse_move(cx, &fx, point(px(1.), px(1.)), false);
        assert!(
            !paints_in(cx, fx.handle, band, c(t.accent)),
            "{id}: dropped at once"
        );
    }
}

/// `panel-resize-contract.spec.ts` "blur retires a panel drag before later
/// pointer movement" and "zoom change retires old-scale pointer work": the
/// sidebar keeps the width it had when the window lost focus, or the zoom
/// changed, however the pointer moves after.
#[gpui_kit::test]
fn blur_or_a_zoom_change_retires_a_sidebar_drag(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200., |_| {});
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    settle(cx, &fx);
    for retire in ["blur", "zoom"] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.sidebar_width = 240.0));
        settle(cx, &fx);
        let from = get(cx, &fx, "sidebar-resize").center();
        let to = point(from.x + px(60.), from.y);
        press_and_move(cx, &fx, from, to);
        match retire {
            "blur" => gpui_kit::VisualTestContext::from_window(fx.handle, cx).deactivate_window(),
            _ => set_zoom(cx, &fx, 150),
        }
        settle(cx, &fx);
        let kept = get(cx, &fx, "sidebar-container").size.width;
        mouse_move(cx, &fx, point(to.x + px(100.), to.y), true);
        release(cx, &fx, point(to.x + px(100.), to.y));
        settle(cx, &fx);
        assert_eq!(
            get(cx, &fx, "sidebar-container").size.width,
            kept,
            "{retire}: later movement is ignored"
        );
        assert!(
            (sidebar_width_setting(cx) - 300.0).abs() < 1.0,
            "{retire}: the moved width was saved: {}",
            sidebar_width_setting(cx)
        );
        set_zoom(cx, &fx, 100);
        cx.update_window(fx.handle, |_, w, _| w.activate_window())
            .unwrap();
        settle(cx, &fx);
    }
}

/// #2567: with nothing typed the rows are grouped, the commands used under
/// "Recent" and the rest by category; a query's rows are one ranked list.
#[gpui_kit::test]
fn the_empty_palette_groups_its_rows_under_headings(cx: &mut TestAppContext) {
    let fx = capture_fixture(cx, |_| {});
    run(cx, &fx, CommandId::ToggleHidden);
    run(cx, &fx, CommandId::CommandPalette);
    let headings = |cx: &mut TestAppContext| -> Vec<(usize, String)> {
        (0..12)
            .flat_map(|ix| {
                texts_of(cx, &fx, ("palette-section", ix))
                    .into_iter()
                    .map(move |text| (ix, text))
            })
            .collect()
    };
    let shown = headings(cx);
    assert_eq!(shown[0], (0, "Recent".to_string()));
    assert_eq!(shown[1], (1, "Navigation".to_string()), "{shown:?}");
    assert_eq!(picker_labels(cx, &fx)[0], "Toggle Hidden Files");
    // The heading stands over its row, and Up to the first row shows it.
    let heading = find(cx, &fx, ("palette-section", 0usize)).expect("heading");
    let row = find(cx, &fx, ("picker-item", 0usize)).expect("row");
    assert!(close(heading.bottom(), f32::from(row.top()), 0.75));
    cx.simulate_input(fx.handle, "toggle");
    settle(cx, &fx);
    assert!(headings(cx).is_empty());
    press(cx, &fx, "escape");
}

/// #2567: a command that opens a picker or switches a mode shows what is set
/// now, a chord is one cap a press, and there are no key hints underneath.
#[gpui_kit::test]
fn palette_rows_show_their_value_and_a_cap_for_each_press(cx: &mut TestAppContext) {
    let fx = capture_fixture(cx, |s| {
        s.theme = "nord".into();
        s.preview_pane_position = "bottom".into();
        s.list_view_columns = 3;
        s.folder_peek = false;
    });
    run(cx, &fx, CommandId::CommandPalette);
    for (query, label, value) in [
        ("switch theme", "Switch Theme...", "Nord"),
        ("dark/light", "Toggle Dark/Light Theme", "Dark"),
        ("switch layout", "Switch Layout...", "Default"),
        ("cycle preview", "Cycle Preview Pane Position", "Bottom"),
        ("column count", "Set List View Column Count", "3 Columns"),
    ] {
        press(cx, &fx, "ctrl-a");
        cx.simulate_input(fx.handle, query);
        settle(cx, &fx);
        assert_eq!(picker_labels(cx, &fx)[0], label);
        let shown = texts_of(cx, &fx, ("palette-value", 0usize));
        assert_eq!(shown, [value], "{label}");
    }
    press(cx, &fx, "ctrl-a");
    cx.simulate_input(fx.handle, "switch theme");
    settle(cx, &fx);
    let caps: Vec<_> = cx
        .update_window(fx.handle, |_, w, _| {
            common::layout::observed(w, "picker-item-0")
                .into_iter()
                .filter(|o| o.id().starts_with("key-cap-"))
                .map(|o| o.rect)
                .collect()
        })
        .unwrap();
    assert_eq!(caps.len(), 2, "Ctrl+K, then Ctrl+T: {caps:?}");
    let texts = texts_of(cx, &fx, "picker");
    for hint in ["Navigate", "Execute", "Close"] {
        assert!(!texts.iter().any(|t| t == hint), "{texts:?}");
    }
    press(cx, &fx, "escape");
}

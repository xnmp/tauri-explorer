//! Window chrome, title bar and platform materials (#2022 batch W2):
//! `e2e/integrated-titlebar.spec.ts`, `e2e/macos-window-controls.spec.ts`,
//! `e2e/macos-vibrancy.spec.ts`, `e2e/window-material.spec.ts` and
//! `e2e-tauri/specs/window-chrome.spec.ts`. The platform is picked through
//! `AppState::window_os` and `AppState::platform_material`, so the macOS
//! and Windows rules run on any host; what only a real compositor shows
//! (the traffic lights, the material itself) is the coordinator's check.

use crate::common;

use std::fs;
use std::rc::Rc;

use common::paint::{paint_at, painted_quads, Paint};
use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::layout::{DEFAULT_ID, FLOATING_ISLANDS_ID};
use explorer_gpui::domain::titlebar::WindowOs;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::workspace::WorkspaceView;
use explorer_platform::translucency::Material;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Pixels, Point,
    TestAppContext, WindowBackgroundAppearance, WindowBounds, WindowDecorations,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

/// A 1200 x 760 window built the way the app builds one (`ui::window_options`)
/// after `configure` set up the process.
fn fixture(cx: &mut TestAppContext, configure: impl FnOnce(&mut AppState)) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    for d in ["Documents", "Pictures"] {
        fs::create_dir_all(root.join(d)).unwrap();
    }
    for f in ["notes.md", "report.pdf"] {
        fs::write(root.join(f), "x").unwrap();
    }
    let start = explorer_gpui::domain::wire::to_wire(&root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.settings.new_tab_home = false;
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.window_os = WindowOs::Linux;
        state.platform_material = None;
        configure(&mut state);
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let mut opts = ui::window_options(cx);
        opts.window_bounds = Some(WindowBounds::Windowed(Bounds {
            origin: Point::default(),
            size: size(px(1200.), px(760.)),
        }));
        ui::open_window(opts, cx, move |w, cx| {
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

fn tab_count(cx: &mut TestAppContext, fx: &Fixture) -> usize {
    fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len())
}

// ── Integrated title bar and window controls ───────────────────────────────

/// `macos-window-controls.spec.ts` (#1756): macOS never draws the custom
/// minimise / maximise / close, whatever Show Window Controls says (its
/// traffic lights stay); Linux and Windows draw all three.
#[gpui_kit::test]
fn macos_shows_no_custom_window_controls_even_with_the_setting_on(cx: &mut TestAppContext) {
    for layout in [DEFAULT_ID, FLOATING_ISLANDS_ID] {
        let mac = fixture(cx, |s| {
            s.window_os = WindowOs::Mac;
            s.settings.show_window_controls = true;
            s.settings.layout_theme = layout.into();
        });
        // Two tabs, so the title row is drawn and could hold the controls.
        run(cx, &mac, CommandId::NewTab);
        assert!(find(cx, &mac, "title-bar").is_some(), "{layout}");
        assert!(find(cx, &mac, "window-controls").is_none(), "{layout}");
        for id in ["window-minimize", "window-maximize", "window-close"] {
            assert!(find(cx, &mac, id).is_none(), "{layout}: {id}");
        }
        for os in [WindowOs::Linux, WindowOs::Windows] {
            let other = fixture(cx, |s| {
                s.window_os = os;
                s.settings.layout_theme = layout.into();
            });
            for id in ["window-minimize", "window-maximize", "window-close"] {
                assert!(find(cx, &other, id).is_some(), "{os:?} {layout}: {id}");
            }
        }
    }
}

/// `macos-window-controls.spec.ts`: Settings omits Show Window Controls on
/// macOS and lists Integrated Title Bar; Linux lists the controls and not
/// the integrated title bar (`settingsSectionRows`).
#[gpui_kit::test]
fn settings_offer_the_integrated_title_bar_on_macos_and_the_controls_elsewhere(
    cx: &mut TestAppContext,
) {
    let mac = fixture(cx, |s| s.window_os = WindowOs::Mac);
    run(cx, &mac, CommandId::OpenSettings);
    cx.update_window(mac.handle, |_, w, cx| {
        w.click("settings-nav-appearance", cx)
    })
    .unwrap();
    settle(cx, &mac);
    assert!(find(cx, &mac, "setting-integrated-title-bar").is_some());
    assert!(find(cx, &mac, "setting-show-window-controls").is_none());
    let linux = fixture(cx, |s| s.window_os = WindowOs::Linux);
    run(cx, &linux, CommandId::OpenSettings);
    cx.update_window(linux.handle, |_, w, cx| {
        w.click("settings-nav-appearance", cx)
    })
    .unwrap();
    settle(cx, &linux);
    assert!(find(cx, &linux, "setting-show-window-controls").is_some());
    assert!(find(cx, &linux, "setting-integrated-title-bar").is_none());
}

/// `integrated-titlebar.spec.ts` and `macos-window-controls.spec.ts`
/// (#1734): a macOS window built with the integrated title bar keeps its
/// title row for one tab, starts it past the traffic lights (70px), and
/// keeps the lone tab (Floating Islands needs it for its island's top edge).
/// Without it, macOS draws no row for one tab (its native title bar is
/// above), and with neither controls nor the integrated bar a lone tab
/// hides the row anywhere.
#[gpui_kit::test]
fn the_integrated_title_bar_holds_the_row_and_clears_the_traffic_lights(cx: &mut TestAppContext) {
    for layout in [DEFAULT_ID, FLOATING_ISLANDS_ID] {
        let fx = fixture(cx, |s| {
            s.window_os = WindowOs::Mac;
            s.settings.integrated_title_bar = true;
            s.settings.layout_theme = layout.into();
        });
        assert_eq!(tab_count(cx, &fx), 1);
        let bar = get(cx, &fx, "title-bar");
        let tab = find(cx, &fx, ("tab", 0usize)).expect("the lone tab is drawn");
        // `.titlebar.integrated`'s 70px, then the strip's 12px floor: the
        // aligned start measures from the strip's own left edge, which the
        // inset already put past the surface's corner (`tabStripPadding`).
        assert_eq!(
            tab.left() - bar.left(),
            px(82.),
            "{layout}: the tab clears the traffic lights: {tab:?}"
        );
        assert!(find(cx, &fx, "window-controls").is_none());
    }

    let native = fixture(cx, |s| {
        s.window_os = WindowOs::Mac;
        s.settings.integrated_title_bar = false;
    });
    assert!(
        find(cx, &native, "title-bar").is_none(),
        "macOS, native title bar, one tab"
    );
    run(cx, &native, CommandId::NewTab);
    let bar = get(cx, &native, "title-bar");
    let tab = find(cx, &native, ("tab", 0usize)).unwrap();
    assert!(
        tab.left() < bar.left() + px(70.),
        "no traffic lights over a native title bar's row: {tab:?}"
    );

    // `integrated-titlebar.spec.ts`: neither the integrated bar nor the
    // controls: a lone tab hides the row (`.tab-area` not visible).
    let neither = fixture(cx, |s| {
        s.settings.integrated_title_bar = false;
        s.settings.show_window_controls = false;
    });
    assert!(find(cx, &neither, "title-bar").is_none());
}

/// `tabStripStart` (#1734, #1856): the Default strip starts past the
/// surface's square corner (16px: the 2px gap and the 14px fillet) while
/// its tabs fit at a comfortable width, and gives that room back, down to
/// the 12px window-edge start, as they crowd.
#[gpui_kit::test]
fn the_strip_gives_its_aligned_start_back_to_crowded_tabs(cx: &mut TestAppContext) {
    let fx = fixture(cx, |s| s.settings.layout_theme = DEFAULT_ID.into());
    let mut starts = Vec::new();
    for _ in 0..18 {
        run(cx, &fx, CommandId::NewTab);
        let bar = get(cx, &fx, "title-bar");
        let first = find(cx, &fx, ("tab", 0usize)).expect("first tab drawn");
        starts.push(f32::from(first.left() - bar.left()));
    }
    assert_eq!(starts[0], 16.0, "{starts:?}");
    assert!(starts.windows(2).all(|w| w[1] <= w[0]), "{starts:?}");
    assert_eq!(*starts.last().unwrap(), 12.0, "{starts:?}");
}

/// "requires restart": the native title bar style is fixed when a window
/// is built, so toggling the setting leaves an open window's row as it
/// was, and the next window follows the new value.
#[gpui_kit::test]
fn the_integrated_title_bar_applies_to_windows_built_after_the_change(cx: &mut TestAppContext) {
    let fx = fixture(cx, |s| {
        s.window_os = WindowOs::Mac;
        s.settings.integrated_title_bar = true;
    });
    run(cx, &fx, CommandId::ToggleIntegratedTitleBar);
    assert!(!cx.read(|cx| AppState::get(cx).settings.integrated_title_bar));
    let bar = get(cx, &fx, "title-bar");
    let tab = find(cx, &fx, ("tab", 0usize)).expect("this window keeps its row");
    assert!(tab.left() >= bar.left() + px(70.));
    let opts = cx.update(|cx| ui::window_options(cx));
    assert!(
        !opts.titlebar.expect("a title bar").appears_transparent,
        "the next window gets the native title bar"
    );
}

/// The window options the app builds windows with: macOS keeps its native
/// title bar unless the integrated title bar asks for the transparent one
/// (`titleBarStyle: "overlay"`), with the lights where macOS puts them;
/// Linux and Windows ask for client-side decorations (`decorations: false`).
#[gpui_kit::test]
fn window_options_follow_the_platform_and_the_integrated_title_bar(cx: &mut TestAppContext) {
    let options = |cx: &mut TestAppContext, os: WindowOs, integrated: bool| {
        cx.update(|cx| {
            let state = cx.global_mut::<AppState>();
            state.window_os = os;
            state.settings.integrated_title_bar = integrated;
            ui::window_options(cx)
        })
    };
    let _fx = fixture(cx, |_| {});
    let mac = options(cx, WindowOs::Mac, true);
    let bar = mac.titlebar.expect("macOS title bar options");
    assert!(bar.appears_transparent);
    assert_eq!(bar.traffic_light_position, None);
    assert!(mac.window_decorations.is_none());
    assert!(
        mac.app_owns_titlebar_drag,
        "the self-drawn bar moves the window; AppKit must not drag it too"
    );
    let mac_native = options(cx, WindowOs::Mac, false);
    assert!(
        !mac_native.app_owns_titlebar_drag,
        "the native bar keeps AppKit's drag"
    );
    assert!(!mac_native.titlebar.unwrap().appears_transparent);
    for os in [WindowOs::Linux, WindowOs::Windows] {
        let o = options(cx, os, true);
        assert!(
            matches!(o.window_decorations, Some(WindowDecorations::Client)),
            "{os:?}: client-side decorations, whatever the macOS-only setting"
        );
    }
}

/// `window-chrome.spec.ts`: the three controls stay at the row's right
/// edge, 34px each, after the tab room, and Maximize is named Restore
/// while the window is maximised (the WebView's `title`/`aria-label`).
#[gpui_kit::test]
fn the_window_controls_are_named_and_sit_flush_right(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| {});
    let width = cx
        .update_window(fx.handle, |_, w, _| w.viewport_size().width)
        .unwrap();
    let close = get(cx, &fx, "window-close");
    let max = get(cx, &fx, "window-maximize");
    let min = get(cx, &fx, "window-minimize");
    assert_eq!(close.right(), width);
    assert_eq!(max.right(), close.left());
    assert_eq!(min.right(), max.left());
    for b in [close, max, min] {
        assert_eq!(b.size.width, px(34.));
    }
    // The names are the buttons' tooltips; GPUI's test platform does not
    // show a hover tooltip, so the tooltip itself is the coordinator's
    // real-compositor check. The label the maximise button names follows
    // the window's state:
    assert_eq!(
        explorer_gpui::ui::window_chrome::maximize_label(true),
        "Restore"
    );
    assert_eq!(
        explorer_gpui::ui::window_chrome::maximize_label(false),
        "Maximize"
    );
}

// ── Window material ────────────────────────────────────────────────────────

/// How much of whatever lies behind the window the painted quads at `p`
/// hide (1 - Π(1 - a)), and their colour composited over black, divided
/// by that share (the colour the surface shows): `materialShot`'s black and
/// white backdrops, solved from the paint model.
fn coverage_at(cx: &mut TestAppContext, fx: &Fixture, p: Point<f32>) -> (f32, [f32; 3]) {
    let (quads, scale) = painted_quads(cx, fx.handle);
    let mut rgb = [0f32; 3];
    let mut alpha = 0f32;
    for q in &quads {
        if let Some(Paint::Solid(c)) = paint_at(q, scale, p) {
            let c = c.to_rgb();
            for (i, ch) in [c.r, c.g, c.b].into_iter().enumerate() {
                rgb[i] = ch * c.a + rgb[i] * (1.0 - c.a);
            }
            alpha = c.a + alpha * (1.0 - c.a);
        }
    }
    if alpha > 0.0 {
        for ch in &mut rgb {
            *ch /= alpha;
        }
    }
    (alpha, rgb)
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| ((x - y) * 255.0).abs())
        .fold(0.0, f32::max)
}

/// Points inside the selected tab, the title-row strip, the navigation
/// bar, the Details header, the pane and the sidebar, clear of text and
/// icons (`macos-vibrancy.spec.ts`'s `probePoints`). The header probe stays
/// inside the pane: the Details header is as wide as its columns.
fn probes(cx: &mut TestAppContext, fx: &Fixture) -> Vec<(&'static str, Point<f32>)> {
    let f = |b: Bounds<Pixels>| {
        Bounds::new(
            point(f32::from(b.origin.x), f32::from(b.origin.y)),
            size(f32::from(b.size.width), f32::from(b.size.height)),
        )
    };
    let selected = fx.ws.read_with(cx, |ws, _| ws.workspace().active_index());
    let tab = f(find(cx, fx, ("tab", selected)).expect("selected tab drawn"));
    let strip = f(get(cx, fx, "title-bar"));
    let nav = f(get(cx, fx, "nav-bar"));
    let header = f(get(cx, fx, "details-header"));
    let pane = f(get(cx, fx, "explorer-pane"));
    let sidebar = f(get(cx, fx, "sidebar-container"));
    vec![
        (
            "pane",
            point(pane.left() + pane.size.width * 0.6, pane.bottom() - 30.),
        ),
        ("tab", point(tab.left() + 6., tab.bottom() - 4.)),
        (
            "strip",
            point(strip.left() + strip.size.width * 0.45, strip.center().y),
        ),
        ("navbar", point(nav.left() + 3., nav.center().y)),
        (
            "header",
            point(header.right().min(pane.right()) - 6., header.top() + 3.),
        ),
        (
            "sidebar",
            point(sidebar.left() + 6., sidebar.bottom() - 20.),
        ),
    ]
}

/// A macOS window under vibrancy with two tabs, so the title row shows.
fn vibrancy(cx: &mut TestAppContext, translucency: Option<u32>) -> Fixture {
    let fx = fixture(cx, |s| {
        s.window_os = WindowOs::Mac;
        s.platform_material = Some(Material::Vibrancy);
        s.settings.translucency = translucency.is_some();
        if let Some(opacity) = translucency {
            s.settings.translucency_opacity = opacity;
        }
        s.settings.theme = "dark".into();
        s.settings.layout_theme = DEFAULT_ID.into();
    });
    run(cx, &fx, CommandId::NewTab);
    fx
}

type Shares = Vec<(&'static str, (f32, [f32; 3]))>;

fn shares(cx: &mut TestAppContext, fx: &Fixture) -> Shares {
    probes(cx, fx)
        .into_iter()
        .map(|(name, p)| (name, coverage_at(cx, fx, p)))
        .collect()
}

fn region(shares: &Shares, name: &str) -> (f32, [f32; 3]) {
    shares.iter().find(|(n, _)| *n == name).unwrap().1
}

/// `macos-vibrancy.spec.ts` (#1789, #1856): under the macOS material the
/// Default layout fades the opaque window uniformly. The tab, navigation
/// bar, header, pane and sidebar are one surface: each hides the same
/// share of the material (0.80 to 0.84 at the default 55%, 0.72 to 0.76
/// at 20%, solid at 100%) and shows the pane's colour; the pane and sidebar
/// keep their opaque colour. The strip shade lies on that surface as on an
/// opaque window: it hides at least as much, stays translucent below 100%,
/// and keeps its opaque shading. Linux (no material) stays opaque whatever
/// the setting.
#[gpui_kit::test]
fn the_default_layout_fades_the_window_uniformly_under_vibrancy(cx: &mut TestAppContext) {
    let opaque_fx = vibrancy(cx, None);
    let opaque = shares(cx, &opaque_fx);
    for (name, (alpha, _)) in &opaque {
        assert!(*alpha > 0.99, "opaque window, {name}: {alpha}");
    }
    for (opacity, low, high) in [
        (55u32, 0.80f32, 0.84f32),
        (20, 0.72, 0.76),
        (100, 0.98, 1.01),
    ] {
        let glass_fx = vibrancy(cx, Some(opacity));
        let glass = shares(cx, &glass_fx);
        let pane = region(&glass, "pane");
        for name in ["tab", "navbar", "header", "pane", "sidebar"] {
            let (alpha, rgb) = region(&glass, name);
            assert!(
                (low..high).contains(&alpha),
                "{opacity}%: {name} hides {alpha:.3} of the material"
            );
            assert!(
                distance(rgb, pane.1) <= 3.0,
                "{opacity}%: {name} is the pane's surface: {rgb:?} vs {:?}",
                pane.1
            );
        }
        for name in ["pane", "sidebar"] {
            let (rgb, was) = (region(&glass, name).1, region(&opaque, name).1);
            assert!(
                distance(rgb, was) <= 3.0,
                "{opacity}%: {name} keeps its opaque colour: {rgb:?} vs {was:?}"
            );
        }
        let strip = region(&glass, "strip");
        assert!(
            strip.0 >= pane.0,
            "{opacity}%: the strip hides {:.3}",
            strip.0
        );
        if opacity < 100 {
            assert!(
                strip.0 < 0.95,
                "{opacity}%: the strip stays translucent: {:.3}",
                strip.0
            );
        }
        let was = region(&opaque, "strip").1;
        assert!(
            distance(strip.1, was) <= 8.0,
            "{opacity}%: the strip keeps its opaque shading: {:?} vs {was:?}",
            strip.1
        );
    }
    // Linux: the setting adds no tint and no transparency.
    let linux = fixture(cx, |s| {
        s.settings.translucency = true;
        s.settings.theme = "dark".into();
    });
    run(cx, &linux, CommandId::NewTab);
    for (name, p) in probes(cx, &linux) {
        let (alpha, _) = coverage_at(cx, &linux, p);
        assert!(alpha > 0.99, "Linux {name}: {alpha}");
    }
}

/// `window-material.spec.ts` (#1757): a window's material is fixed when it
/// is built: its native background (`WindowOptions::window_background`)
/// and its surfaces follow the material it was built with, and toggling
/// Translucency later changes neither, while the next window follows the
/// new setting. Each platform's material maps to its GPUI backdrop.
#[gpui_kit::test]
fn a_window_keeps_the_material_it_was_built_with(cx: &mut TestAppContext) {
    let background =
        |cx: &mut TestAppContext| cx.update(|cx| ui::window_options(cx).window_background);
    let fx = vibrancy(cx, Some(55));
    assert_eq!(background(cx), WindowBackgroundAppearance::Blurred);
    let probe = probes(cx, &fx)[0].1;
    let built = coverage_at(cx, &fx, probe).0;
    assert!(built < 0.9, "built translucent: {built}");

    run(cx, &fx, CommandId::ToggleTranslucency);
    assert!(!cx.read(|cx| AppState::get(cx).settings.translucency));
    assert_eq!(
        cx.update_window(fx.handle, |_, w, cx| ui::layout::window_material(w, cx))
            .unwrap(),
        Some(Material::Vibrancy)
    );
    let after = coverage_at(cx, &fx, probe).0;
    assert!(
        (after - built).abs() < 0.01,
        "the live window keeps its glass: {built} -> {after}"
    );
    assert_eq!(
        background(cx),
        WindowBackgroundAppearance::Opaque,
        "the next window is built opaque"
    );

    for (material, want) in [
        (Some(Material::Acrylic), WindowBackgroundAppearance::Blurred),
        (
            Some(Material::Mica),
            WindowBackgroundAppearance::MicaBackdrop,
        ),
        (None, WindowBackgroundAppearance::Opaque),
    ] {
        let got = cx.update(|cx| {
            let state = cx.global_mut::<AppState>();
            state.platform_material = material;
            state.settings.translucency = true;
            ui::window_options(cx).window_background
        });
        assert_eq!(got, want, "{material:?}");
    }
}

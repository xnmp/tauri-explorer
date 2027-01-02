//! Headless tests for the PDF preview (`e2e/pdf-preview.spec.ts`,
//! `pdf-fullscreen-arrows.spec.ts`, `pdf-preview-narrow-controls.spec.ts`):
//! the repo's three-page fixture in a temp dir, drawn by the shell's own
//! binary as the out-of-process helper, driven with simulated input. Each
//! test asserts what the viewer shows: the page number, the drawn page's
//! centre colour, where the page sits in the viewport, what opened.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::toast::ToastKind;
use explorer_gpui::model::pdf_raster::Inks;
use explorer_gpui::model::svg_raster::{Helper, FAULTS_ENV};
use explorer_gpui::model::svg_worker::SvgWorker;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::preview::pdf::{Control, PdfViewer};
use explorer_gpui::ui::preview::PreviewView;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, InputEvent as _,
    Modifiers, Pixels, Point, TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

const LANDMARKS: &[u8] =
    include_bytes!("../../../../../src/lib/api/fixtures/preview-landmarks.pdf");
const RED: [u8; 4] = [255, 0, 0, 255];
const PURPLE: [u8; 4] = [153, 0, 204, 255];
const ORANGE: [u8; 4] = [255, 128, 0, 255];
const PROOF: &str = "https://example.com/pdf-proof";

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    watcher: ManualWatcher,
    opened: Arc<Mutex<Vec<String>>>,
}

/// root/{a-first.txt, report.pdf, z-last.txt}; `pdf` is report.pdf's bytes.
fn fixture(cx: &mut TestAppContext, pdf: &[u8]) -> Fixture {
    fixture_with(cx, pdf, |_| {})
}

fn fixture_with(
    cx: &mut TestAppContext,
    pdf: &[u8],
    configure: impl FnOnce(&mut AppState),
) -> Fixture {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::write(root.join("a-first.txt"), "first").unwrap();
    fs::write(root.join("report.pdf"), pdf).unwrap();
    fs::write(root.join("z-last.txt"), "last").unwrap();
    let start = explorer_gpui::domain::wire::to_wire(&root);
    let watcher = ManualWatcher::default();
    let opened = Arc::new(Mutex::new(Vec::new()));
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        state.svg = Arc::new(SvgWorker::new(Some(helper())));
        let record = opened.clone();
        state.pdf_links = Arc::new(move |url| {
            record.lock().unwrap().push(url);
            Box::pin(async { Ok(()) })
        });
        configure(&mut state);
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1200.), px(800.)),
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
        watcher,
        opened,
    };
    settle(cx, &fx);
    fx
}

/// The shell's binary as the helper, its debug-only faults armed with a
/// fresh scratch folder.
fn helper() -> Helper {
    let scratch = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))
        .unwrap()
        .keep();
    Helper::at(env!("CARGO_BIN_EXE_explorer-gpui")).with_env(FAULTS_ENV, scratch)
}

/// Runs the scheduler and draws until the preview and its PDF viewer are
/// idle (pages are drawn by a child process, in real time; up to 20 s).
fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    for _ in 0..2000 {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
                .unwrap();
        }
        let busy = preview(cx, fx, |p| p.is_loading())
            || viewer(cx, fx).is_some_and(|v| !v.read_with(cx, |v, _| v.is_idle()));
        if !busy {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the preview never settled");
}

fn preview<R>(cx: &mut TestAppContext, fx: &Fixture, f: impl FnOnce(&PreviewView) -> R) -> R {
    fx.ws.read_with(cx, |ws, cx| f(ws.preview().read(cx)))
}

fn viewer(cx: &mut TestAppContext, fx: &Fixture) -> Option<Entity<PdfViewer>> {
    preview(cx, fx, |p| p.pdf().cloned())
}

fn pdf<R>(cx: &mut TestAppContext, fx: &Fixture, f: impl FnOnce(&PdfViewer) -> R) -> R {
    let v = viewer(cx, fx).expect("a PDF is shown");
    v.read_with(cx, |v, _| f(v))
}

fn with_window<R>(
    cx: &mut TestAppContext,
    fx: &Fixture,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    cx.update_window(fx.handle, |_, w, cx| f(w, cx)).unwrap()
}

/// One raw key press (`down`, `held` for an auto-repeat) or release, as
/// the platform sends them; `keys` only presses.
fn key_event(cx: &mut TestAppContext, fx: &Fixture, down: bool, key: &'static str, held: bool) {
    let keystroke = gpui_kit::Keystroke::parse(key).unwrap();
    with_window(cx, fx, move |w, cx| {
        let event = if down {
            gpui_kit::PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
                keystroke,
                is_held: held,
                prefer_character_input: false,
            })
        } else {
            gpui_kit::PlatformInput::KeyUp(gpui_kit::KeyUpEvent { keystroke })
        };
        w.dispatch_event(event, cx);
    });
    settle(cx, fx);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn lapse(cx: &mut TestAppContext, fx: &Fixture) {
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx, fx);
}

fn select(cx: &mut TestAppContext, fx: &Fixture, prefix: &str) {
    lapse(cx, fx);
    let strokes: Vec<String> = prefix.chars().map(String::from).collect();
    keys(cx, fx, &strokes.join(" "));
    lapse(cx, fx);
}

fn selected(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane()
            .read(cx)
            .state
            .selected_entries()
            .into_iter()
            .map(|(p, _)| explorer_gpui::domain::paths::basename(&p).to_string())
            .collect()
    })
}

fn update_settings(
    cx: &mut TestAppContext,
    fx: &Fixture,
    f: impl FnOnce(&mut explorer_gpui::domain::settings::Settings),
) {
    cx.update(|cx| AppState::update_settings(cx, f));
    settle(cx, fx);
}

/// Selects report.pdf and shows the preview, at app `zoom` percent.
fn open(cx: &mut TestAppContext, fx: &Fixture, zoom: f64) {
    update_settings(cx, fx, |s| s.zoom_level = zoom);
    select(cx, fx, "re");
    lapse(cx, fx);
    keys(cx, fx, "space");
    settle(cx, fx);
    assert!(pdf(cx, fx, |v| v.is_ready()), "the first page is drawn");
}

fn bounds(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> Bounds<Pixels> {
    let id = id.into();
    with_window(cx, fx, |w, _| w.find(id).bounds())
}

fn exists(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, fx, |w, _| w.try_find(id).is_some())
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: &'static str) {
    with_window(cx, fx, |w, cx| w.click(id, cx));
    settle(cx, fx);
}

fn input(cx: &mut TestAppContext, fx: &Fixture, event: gpui_kit::PlatformInput) {
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(event, cx);
    })
    .unwrap();
    settle(cx, fx);
}

fn down(at: Point<Pixels>) -> gpui_kit::PlatformInput {
    gpui_kit::MouseDownEvent {
        button: gpui_kit::MouseButton::Left,
        position: at,
        modifiers: Default::default(),
        click_count: 1,
        first_mouse: false,
    }
    .to_platform_input()
}

fn moved(at: Point<Pixels>, held: bool) -> gpui_kit::PlatformInput {
    gpui_kit::MouseMoveEvent {
        position: at,
        pressed_button: held.then_some(gpui_kit::MouseButton::Left),
        modifiers: Default::default(),
    }
    .to_platform_input()
}

fn up(at: Point<Pixels>) -> gpui_kit::PlatformInput {
    gpui_kit::MouseUpEvent {
        button: gpui_kit::MouseButton::Left,
        position: at,
        modifiers: Default::default(),
        click_count: 1,
    }
    .to_platform_input()
}

fn wheel(at: Point<Pixels>, dy: f32, control: bool) -> gpui_kit::PlatformInput {
    gpui_kit::ScrollEvent {
        position: at,
        delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(dy))),
        modifiers: Modifiers {
            control,
            ..Default::default()
        },
        touch_phase: gpui_kit::TouchPhase::Moved,
        source: Default::default(),
    }
    .to_platform_input()
}

/// A press, a drag through `steps` points to `to`, and the release there.
fn drag(cx: &mut TestAppContext, fx: &Fixture, from: Point<Pixels>, to: Point<Pixels>) {
    input(cx, fx, moved(from, false));
    input(cx, fx, down(from));
    for i in 1..=5 {
        let t = i as f32 / 5.;
        input(cx, fx, moved(from + (to - from) * t, true));
    }
    input(cx, fx, up(to));
}

fn click_at(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>) {
    input(cx, fx, moved(at, false));
    input(cx, fx, down(at));
    input(cx, fx, up(at));
}

fn page_count(cx: &mut TestAppContext, fx: &Fixture) -> String {
    pdf(cx, fx, |v| v.page_label())
}

fn zoom(cx: &mut TestAppContext, fx: &Fixture) -> String {
    pdf(cx, fx, |v| v.zoom_label())
}

/// The page's centre as the document has it, before the theme's inks.
fn colour(cx: &mut TestAppContext, fx: &Fixture) -> Option<[u8; 4]> {
    let seen = pdf(cx, fx, |v| v.page_center_color())?;
    let inks = cx.update(|cx| {
        let t = ui::theme::Tokens::get(cx).t;
        Inks {
            text: [t.text_primary.0, t.text_primary.1, t.text_primary.2],
            paper: [t.background.0, t.background.1, t.background.2],
        }
    });
    let is = |c: &[u8; 4]| inks.apply([c[0], c[1], c[2]]) == seen[..3];
    Some([RED, PURPLE, ORANGE].into_iter().find(is).unwrap_or(seen))
}

fn fullscreen(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    preview(cx, fx, |p| p.is_fullscreen())
}

/// The page box and the viewport box, window pixels.
fn geometry(cx: &mut TestAppContext, fx: &Fixture) -> (Bounds<Pixels>, Bounds<Pixels>) {
    (bounds(cx, fx, "pdf-page"), bounds(cx, fx, "pdf-viewport"))
}

fn assert_centred(cx: &mut TestAppContext, fx: &Fixture, at: &str) {
    let (page, viewport) = geometry(cx, fx);
    let d = page.center() - viewport.center();
    assert!(
        f32::from(d.x).abs() < 2. && f32::from(d.y).abs() < 2.,
        "{at}: page {page:?} centred in {viewport:?}"
    );
}

/// Fit, then the zoom-in button until `percent`.
fn zoom_to(cx: &mut TestAppContext, fx: &Fixture, percent: u32) {
    click(cx, fx, "pdf-fit");
    for _ in (100..percent).step_by(10) {
        click(cx, fx, "pdf-zoom-in");
    }
    assert_eq!(zoom(cx, fx), format!("{percent}%"));
    assert!(pdf(cx, fx, |v| v.is_ready()));
}

fn focus(
    cx: &mut TestAppContext,
    fx: &Fixture,
    f: impl FnOnce(&mut PdfViewer, &mut gpui_kit::Window, &mut gpui_kit::Context<PdfViewer>),
) {
    let v = viewer(cx, fx).unwrap();
    with_window(cx, fx, |w, cx| v.update(cx, |v, cx| f(v, w, cx)));
    settle(cx, fx);
}

fn expect_page(cx: &mut TestAppContext, fx: &Fixture, number: u32, fs: bool, at: &str) {
    assert_eq!(page_count(cx, fx), format!("{number} / 3"), "{at}");
    assert!(pdf(cx, fx, |v| v.is_ready()), "{at}: drawn");
    assert_eq!(
        colour(cx, fx),
        Some([RED, PURPLE, ORANGE][number as usize - 1]),
        "{at}: page {number}'s colour"
    );
    assert_eq!(fullscreen(cx, fx), fs, "{at}: fullscreen");
    assert_eq!(selected(cx, fx), ["report.pdf"], "{at}: still selected");
}

// ── Pages, fit and zoom (#728) ────────────────────────────────────────────

/// TEXT-O1: the toolbar's Fit is a `<button>`: the UA stylesheet's
/// `letter-spacing: normal`, not the body's -0.01em.
#[gpui_kit::test]
fn toolbar_fit_has_form_control_tracking(cx: &mut TestAppContext) {
    let fx = fixture(cx, LANDMARKS);
    open(cx, &fx, 100.);
    let (painted, webkit) = common::form_control_text_widths(cx, fx.handle, |t| t == "Fit");
    assert!(
        (painted - webkit).abs() < 0.01,
        "TEXT-O1 PDF toolbar Fit: {painted} vs WebKit's {webkit}"
    );
}

/// `PDF fit, 130% center and mixed-size page content`: each page fits the
/// viewport, centred; a toolbar zoom keeps the centre; pages of another
/// shape fit too; Next stops at the last page.
#[gpui_kit::test]
fn pages_fit_centred_and_zoom_about_the_centre(cx: &mut TestAppContext) {
    for app_zoom in [100., 150.] {
        let fx = fixture(cx, LANDMARKS);
        open(cx, &fx, app_zoom);
        let at = format!("app zoom {app_zoom}");
        assert_eq!(page_count(cx, &fx), "1 / 3");
        assert_eq!(colour(cx, &fx), Some(RED), "{at}");
        assert_centred(cx, &fx, &at);
        let (before, viewport) = geometry(cx, &fx);
        assert!(
            before.size.width < viewport.size.width && before.size.height < viewport.size.height
        );
        // Drawn for the screen: as many device pixels as it covers.
        let device = with_window(cx, &fx, |w, _| w.scale_factor());
        let (w, _) = pdf(cx, &fx, |v| v.drawn_pixels()).unwrap();
        assert!(
            (w as f32 - f32::from(before.size.width) * device).abs() <= 2.,
            "{at}: drawn at {w} for {before:?}"
        );

        zoom_to(cx, &fx, 130);
        let (after, _) = geometry(cx, &fx);
        let ratio = f32::from(after.size.width) / f32::from(before.size.width);
        assert!((ratio - 1.3).abs() < 0.01, "{at}: {ratio}");
        assert_centred(cx, &fx, &format!("{at}, 130%"));
        let (w, _) = pdf(cx, &fx, |v| v.drawn_pixels()).unwrap();
        assert!(
            (w as f32 - f32::from(after.size.width) * device).abs() <= 2.,
            "{at}: redrawn at the zoom"
        );

        click(cx, &fx, "pdf-next");
        assert_eq!(page_count(cx, &fx), "2 / 3");
        assert_eq!(colour(cx, &fx), Some(PURPLE), "{at}");
        assert_eq!(zoom(cx, &fx), "100%", "a new page opens at fit");
        let (landscape, _) = geometry(cx, &fx);
        assert!(landscape.size.width > landscape.size.height);
        assert_centred(cx, &fx, &format!("{at}, page 2"));
        click(cx, &fx, "pdf-next");
        assert_eq!(colour(cx, &fx), Some(ORANGE), "{at}");
        click(cx, &fx, "pdf-next");
        assert_eq!(page_count(cx, &fx), "3 / 3", "Next stops at the last page");
        click(cx, &fx, "pdf-previous");
        assert_eq!(page_count(cx, &fx), "2 / 3");
    }
}

// ── Hand panning and the wheel (#729) ─────────────────────────────────────

/// `PDF hand navigation, wheel anchor and fit reset`: a drag pans the
/// zoomed page by exactly the pointer's travel, Ctrl+wheel zooms keeping
/// the page point under the pointer, Fit recentres; none of it changes
/// fullscreen or the selection.
#[gpui_kit::test]
fn a_zoomed_page_pans_by_hand_and_the_wheel_zooms_at_the_pointer(cx: &mut TestAppContext) {
    for (app_zoom, fs) in [(100., false), (150., false), (100., true), (150., true)] {
        let fx = fixture(cx, LANDMARKS);
        open(cx, &fx, app_zoom);
        let at = format!("app zoom {app_zoom}, fullscreen {fs}");
        if fs {
            click(cx, &fx, "pdf-fullscreen");
            assert!(fullscreen(cx, &fx), "{at}");
        }
        zoom_to(cx, &fx, 400);
        let (initial, viewport) = geometry(cx, &fx);
        let start = viewport.center();
        input(cx, &fx, moved(start, false));
        input(cx, &fx, down(start));
        for i in 1..=5 {
            let t = i as f32 / 5.;
            input(cx, &fx, moved(start + point(px(-60.), px(-50.)) * t, true));
        }
        let (held, _) = geometry(cx, &fx);
        assert_eq!(
            held.center() - initial.center(),
            point(px(-60.), px(-50.)),
            "{at}: follows while held"
        );
        let dragged = cx.update(|cx| cx.has_active_drag());
        assert!(!dragged, "{at}: the page moves, not the pane");
        input(cx, &fx, up(start + point(px(-60.), px(-50.))));
        let (panned, _) = geometry(cx, &fx);
        let d = panned.center() - initial.center();
        assert!(
            (f32::from(d.x) + 60.).abs() < 1. && (f32::from(d.y) + 50.).abs() < 1.,
            "{at}: panned {d:?}"
        );
        assert_eq!(
            fullscreen(cx, &fx),
            fs,
            "{at}: a drag never toggles fullscreen"
        );

        let anchor = start + point(px(20.), px(20.));
        let u = (
            f32::from(anchor.x - panned.origin.x) / f32::from(panned.size.width),
            f32::from(anchor.y - panned.origin.y) / f32::from(panned.size.height),
        );
        input(cx, &fx, moved(anchor, false));
        input(cx, &fx, wheel(anchor, 100., true));
        assert_eq!(zoom(cx, &fx), "460%", "{at}");
        let (wheeled, _) = geometry(cx, &fx);
        let x = f32::from(wheeled.origin.x) + u.0 * f32::from(wheeled.size.width);
        let y = f32::from(wheeled.origin.y) + u.1 * f32::from(wheeled.size.height);
        assert!(
            (x - f32::from(anchor.x)).abs() < 2. && (y - f32::from(anchor.y)).abs() < 2.,
            "{at}: the point under the pointer stays ({x}, {y}) vs {anchor:?}"
        );
        // Plain wheel pans a zoomed page.
        input(cx, &fx, wheel(anchor, -30., false));
        let (scrolled, _) = geometry(cx, &fx);
        assert_eq!(scrolled.origin.y - wheeled.origin.y, px(-30.), "{at}");
        assert_eq!(
            page_count(cx, &fx),
            "1 / 3",
            "{at}: a zoomed wheel pans, not pages"
        );

        click(cx, &fx, "pdf-fit");
        assert_centred(cx, &fx, &format!("{at}, fit"));
        assert_eq!(fullscreen(cx, &fx), fs, "{at}");
        assert_eq!(selected(cx, &fx), ["report.pdf"], "{at}");
        // At fit the wheel turns pages.
        input(cx, &fx, wheel(anchor, -40., false));
        assert_eq!(page_count(cx, &fx), "2 / 3", "{at}");
    }
}

/// At fit there is nothing to pan: the page and the space round it drag the
/// preview to another edge (#2473), and its buttons do not.
#[gpui_kit::test]
fn a_page_at_fit_drags_the_preview_and_its_buttons_do_not(cx: &mut TestAppContext) {
    let fx = fixture(cx, LANDMARKS);
    open(cx, &fx, 100.);
    let files = bounds(cx, &fx, "pane-column");
    let to = point(files.center().x, files.bottom() - px(30.));
    let docked = |cx: &mut TestAppContext| {
        cx.update(|cx| AppState::get(cx).settings.preview_pane_position.clone())
    };
    let before = docked(cx);
    let button = bounds(cx, &fx, "pdf-zoom-in").center();
    drag(cx, &fx, button, to);
    assert_eq!(docked(cx), before, "a button");

    let (page, viewport) = geometry(cx, &fx);
    let round = point(viewport.center().x, viewport.bottom() - px(4.));
    assert!(!page.contains(&round));
    for from in [page.origin + point(px(12.), px(12.)), round] {
        drag(cx, &fx, from, to);
        assert_eq!(docked(cx), "bottom", "from {from:?}");
        assert!(!fullscreen(cx, &fx), "no click");
        update_settings(cx, &fx, |s| s.preview_pane_position = "right".into());
    }
}

/// `PDF pointer cancellation`: a pan whose button went away unseen ends,
/// and later motion and the release move nothing.
#[gpui_kit::test]
fn a_lost_pan_ends_and_later_motion_moves_nothing(cx: &mut TestAppContext) {
    let fx = fixture(cx, LANDMARKS);
    open(cx, &fx, 150.);
    zoom_to(cx, &fx, 400);
    let (_, viewport) = geometry(cx, &fx);
    let start = viewport.center();
    input(cx, &fx, moved(start, false));
    input(cx, &fx, down(start));
    input(cx, &fx, moved(start - point(px(30.), px(30.)), true));
    let (moving, _) = geometry(cx, &fx);
    // The button came up outside the window: the next motion has none.
    input(cx, &fx, moved(start - point(px(40.), px(40.)), false));
    let (cancelled, _) = geometry(cx, &fx);
    assert_eq!(cancelled, moving, "a buttonless motion does not pan");
    input(cx, &fx, moved(start - point(px(70.), px(70.)), true));
    input(cx, &fx, up(start - point(px(70.), px(70.))));
    assert_eq!(geometry(cx, &fx).0, cancelled, "later motion moves nothing");
    assert!(!fullscreen(cx, &fx));
}

// ── Links (#729) ──────────────────────────────────────────────────────────

fn link_box(cx: &mut TestAppContext, fx: &Fixture, label: &str) -> Bounds<Pixels> {
    with_window(cx, fx, |w, _| w.find_by_label(label).bounds())
}

/// `PDF links remain usable and a drag over a link does not activate`.
#[gpui_kit::test]
fn a_drag_from_a_link_pans_and_a_click_opens_it(cx: &mut TestAppContext) {
    for app_zoom in [100., 150.] {
        let fx = fixture(cx, LANDMARKS);
        open(cx, &fx, app_zoom);
        zoom_to(cx, &fx, 130);
        let link = link_box(cx, &fx, PROOF);
        let (before, _) = geometry(cx, &fx);
        drag(
            cx,
            &fx,
            link.center(),
            link.center() + point(px(35.), px(-30.)),
        );
        assert!(fx.opened.lock().unwrap().is_empty(), "a drag opens nothing");
        assert_ne!(geometry(cx, &fx).0, before, "it panned");
        let link = link_box(cx, &fx, PROOF);
        click_at(cx, &fx, link.center());
        assert_eq!(
            *fx.opened.lock().unwrap(),
            [PROOF],
            "a click opens it, zoomed"
        );
        fx.opened.lock().unwrap().clear();
        click(cx, &fx, "pdf-fit");
        let link = link_box(cx, &fx, PROOF);
        click_at(cx, &fx, link.center());
        assert_eq!(*fx.opened.lock().unwrap(), [PROOF], "and at fit");
        assert!(!fullscreen(cx, &fx), "a link click is not a page click");
        let internal = link_box(cx, &fx, "Go to page 2");
        click_at(cx, &fx, internal.center());
        assert_eq!(page_count(cx, &fx), "2 / 3");
        assert_eq!(colour(cx, &fx), Some(PURPLE));
    }
}

/// A link the platform refuses to open says so in a toast.
#[gpui_kit::test]
fn a_link_that_cannot_open_shows_a_toast(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, LANDMARKS, |state| {
        state.pdf_links = Arc::new(|_| Box::pin(async { Err("no handler".to_string()) }));
    });
    open(cx, &fx, 100.);
    let link = link_box(cx, &fx, PROOF);
    click_at(cx, &fx, link.center());
    let toasts = fx.ws.read_with(cx, |ws, _| ws.toasts());
    assert!(
        toasts.contains(&(ToastKind::Error, "Cannot open PDF link: no handler".into())),
        "{toasts:?}"
    );
}

/// `PDF rejected internal link shows a visible error`: a link whose
/// destination does not resolve hides the page behind the error.
#[gpui_kit::test]
fn a_broken_internal_link_shows_an_error_instead_of_the_page(cx: &mut TestAppContext) {
    let broken = ascii().replace("/Dest [5 0 R", "/Dest [9 0 R");
    assert_eq!(broken.len(), LANDMARKS.len(), "same length, offsets intact");
    let fx = fixture(cx, broken.as_bytes());
    open(cx, &fx, 100.);
    let internal = link_box(cx, &fx, "PDF link");
    click_at(cx, &fx, internal.center());
    let message = pdf(cx, &fx, |v| v.message()).unwrap();
    assert!(message.starts_with("Cannot preview PDF"), "{message}");
    assert!(exists(cx, &fx, "pdf-message"));
    assert!(!pdf(cx, &fx, |v| v.is_ready()), "the page is hidden");
}

/// The fixture as text (it is ASCII), to edit.
fn ascii() -> String {
    std::str::from_utf8(LANDMARKS)
        .expect("an ASCII fixture")
        .to_string()
}

/// `PDF malformed data reports an error and no previous document canvas`.
#[gpui_kit::test]
fn a_malformed_pdf_reports_an_error_and_draws_no_page(cx: &mut TestAppContext) {
    let fx = fixture(cx, b"%PDF-1.7\nthis is not a document\n%%EOF\n");
    update_settings(cx, &fx, |s| s.zoom_level = 100.);
    select(cx, &fx, "re");
    lapse(cx, &fx);
    keys(cx, &fx, "space");
    let message = pdf(cx, &fx, |v| v.message()).unwrap();
    assert!(message.starts_with("Cannot preview PDF: "), "{message}");
    assert!(!pdf(cx, &fx, |v| v.is_ready()));
    assert_eq!(pdf(cx, &fx, |v| v.drawn_pixels()), None);
}

// ── Fullscreen and the keyboard (#1010, R:comp-30) ────────────────────────

/// `PDF fullscreen and keyboard navigation`: a click on the page at fit
/// enters fullscreen, where PageDown, + and 0 work and Escape leaves.
#[gpui_kit::test]
fn a_page_click_goes_fullscreen_where_keys_page_and_zoom(cx: &mut TestAppContext) {
    for app_zoom in [100., 150.] {
        let fx = fixture(cx, LANDMARKS);
        open(cx, &fx, app_zoom);
        let (page, _) = geometry(cx, &fx);
        // Away from the page's links.
        click_at(cx, &fx, page.origin + point(px(8.), px(8.)));
        assert!(fullscreen(cx, &fx));
        keys(cx, &fx, "pagedown");
        assert_eq!(colour(cx, &fx), Some(PURPLE));
        keys(cx, &fx, "+");
        assert_eq!(zoom(cx, &fx), "110%");
        keys(cx, &fx, "0");
        assert_eq!(zoom(cx, &fx), "100%");
        keys(cx, &fx, "escape");
        assert!(!fullscreen(cx, &fx));
        assert_eq!(colour(cx, &fx), Some(PURPLE), "the page stays");
    }
}

/// #2706: Left and Right step to the previous and next file, and go on
/// stepping, from the pane, filling the window and in the large card.
#[gpui_kit::test]
fn arrows_step_to_the_next_file_not_page(cx: &mut TestAppContext) {
    for place in ["pane", "window", "card"] {
        let fx = fixture(cx, LANDMARKS);
        open(cx, &fx, 150.);
        match place {
            "pane" => focus(cx, &fx, |v, w, cx| v.focus_viewport(w, cx)),
            "window" => click(cx, &fx, "pdf-fullscreen"),
            _ => {
                cx.dispatch_action(fx.handle, Run::keys(CommandId::OpenLargePreview));
                settle(cx, &fx);
            }
        }
        for (key, name) in [
            ("right", "z-last.txt"),
            ("left", "report.pdf"),
            ("left", "a-first.txt"),
            ("right", "report.pdf"),
        ] {
            keys(cx, &fx, key);
            assert_eq!(selected(cx, &fx), [name], "{key} in the {place}");
            assert_eq!(fullscreen(cx, &fx), place != "pane", "{key} in the {place}");
        }
    }
}

/// A zoomed page pans with the arrows, as a zoomed picture does, also with
/// the preview, not the viewport, holding the keyboard.
#[gpui_kit::test]
fn fullscreen_arrows_pan_a_zoomed_page(cx: &mut TestAppContext) {
    let fx = fixture(cx, LANDMARKS);
    open(cx, &fx, 100.);
    click(cx, &fx, "pdf-fullscreen");
    // Zoomed from the keyboard: a pressed button would keep the keys.
    keys(cx, &fx, &["+"; 20].join(" "));
    let (before, _) = geometry(cx, &fx);
    keys(cx, &fx, "left");
    assert_eq!(geometry(cx, &fx).0.origin.x - before.origin.x, px(60.));
    expect_page(cx, &fx, 1, true, "zoomed left");
    keys(cx, &fx, "enter");
    assert!(fullscreen(cx, &fx), "Enter toggles only from the viewport");
}

/// `fullscreen PDF arrows respect focused links, buttons`: Enter and Space
/// activate them, and the arrows still step to another file (#2706).
#[gpui_kit::test]
fn a_focused_link_or_button_keeps_its_keys_but_the_arrows(cx: &mut TestAppContext) {
    let fx = fixture(cx, LANDMARKS);
    open(cx, &fx, 150.);
    click(cx, &fx, "pdf-fullscreen");
    let proof = pdf(cx, &fx, |v| v.link_index(PROOF)).expect("the proof link");
    focus(cx, &fx, |v, w, cx| v.focus_link(proof, w, cx));
    assert!(
        with_window(cx, &fx, |w, cx| viewer_of(&fx, cx)
            .read(cx)
            .control_focused(w)),
        "focused"
    );
    keys(cx, &fx, "enter");
    assert_eq!(*fx.opened.lock().unwrap(), [PROOF], "Enter opens it");

    focus(cx, &fx, |v, w, cx| v.focus_control(Control::Next, w, cx));
    keys(cx, &fx, "enter");
    expect_page(cx, &fx, 2, true, "Enter presses it");
    key_event(cx, &fx, false, "enter", false);
    expect_page(cx, &fx, 2, true, "Enter's release presses nothing");
    key_event(cx, &fx, true, "space", false);
    key_event(cx, &fx, true, "space", true);
    expect_page(cx, &fx, 2, true, "Space's press only arms it");
    key_event(cx, &fx, false, "space", false);
    expect_page(cx, &fx, 3, true, "Space's release presses it once");
    keys(cx, &fx, "right");
    assert_eq!(selected(cx, &fx), ["z-last.txt"], "not the button's key");
    keys(cx, &fx, "escape");
    assert!(!fullscreen(cx, &fx), "Escape still leaves");
}

/// Review round 5: Space armed on Next, focus away and back, then its
/// release presses nothing (the button left `:active` on the blur;
/// `ButtonKeys::focus`).
#[gpui_kit::test]
fn a_space_armed_on_a_blurred_page_button_presses_nothing(cx: &mut TestAppContext) {
    let fx = fixture(cx, LANDMARKS);
    open(cx, &fx, 150.);
    focus(cx, &fx, |v, w, cx| v.focus_control(Control::Next, w, cx));
    key_event(cx, &fx, true, "space", false);
    focus(cx, &fx, |v, w, cx| v.focus_viewport(w, cx));
    focus(cx, &fx, |v, w, cx| v.focus_control(Control::Next, w, cx));
    key_event(cx, &fx, false, "space", false);
    expect_page(cx, &fx, 1, false, "the blur disarmed Next");
    key_event(cx, &fx, true, "space", false);
    key_event(cx, &fx, false, "space", false);
    expect_page(cx, &fx, 2, false, "a fresh Space presses it");
}

fn viewer_of(fx: &Fixture, cx: &mut gpui_kit::App) -> Entity<PdfViewer> {
    fx.ws.read(cx).preview().read(cx).pdf().cloned().unwrap()
}

/// `PDF page buttons, vertical page keys, zoom and docked sibling arrows`.
#[gpui_kit::test]
fn page_keys_zoom_keys_and_docked_arrows_step_files(cx: &mut TestAppContext) {
    let fx = fixture(cx, LANDMARKS);
    open(cx, &fx, 150.);
    click(cx, &fx, "pdf-fullscreen");
    click(cx, &fx, "pdf-next");
    expect_page(cx, &fx, 2, true, "Next");
    click(cx, &fx, "pdf-previous");
    expect_page(cx, &fx, 1, true, "Previous");
    focus(cx, &fx, |v, w, cx| v.focus_viewport(w, cx));
    keys(cx, &fx, "pagedown");
    expect_page(cx, &fx, 2, true, "PageDown");
    keys(cx, &fx, "pageup");
    expect_page(cx, &fx, 1, true, "PageUp");
    keys(cx, &fx, "end");
    expect_page(cx, &fx, 3, true, "End");
    keys(cx, &fx, "home");
    expect_page(cx, &fx, 1, true, "Home");
    keys(cx, &fx, "+");
    assert_eq!(zoom(cx, &fx), "110%");
    keys(cx, &fx, "-");
    assert_eq!(zoom(cx, &fx), "100%");
    keys(cx, &fx, "+");
    keys(cx, &fx, "0");
    assert_eq!(zoom(cx, &fx), "100%");
    keys(cx, &fx, "escape");
    expect_page(cx, &fx, 1, false, "docked");
    // Docked, the viewport's Left at fit steps to the previous file.
    focus(cx, &fx, |v, w, cx| v.focus_viewport(w, cx));
    keys(cx, &fx, "left");
    assert_eq!(selected(cx, &fx), ["a-first.txt"]);
    assert!(viewer(cx, &fx).is_none(), "the PDF is gone");
    assert!(!fullscreen(cx, &fx));
}

/// Enter on the docked viewport goes fullscreen; a zoomed docked page pans
/// with the arrows instead of stepping files.
#[gpui_kit::test]
fn docked_enter_goes_fullscreen_and_zoomed_arrows_pan(cx: &mut TestAppContext) {
    let fx = fixture(cx, LANDMARKS);
    open(cx, &fx, 100.);
    zoom_to(cx, &fx, 200);
    focus(cx, &fx, |v, w, cx| v.focus_viewport(w, cx));
    let (before, _) = geometry(cx, &fx);
    keys(cx, &fx, "left");
    assert_eq!(geometry(cx, &fx).0.origin.x - before.origin.x, px(60.));
    assert_eq!(selected(cx, &fx), ["report.pdf"]);
    keys(cx, &fx, "enter");
    assert!(fullscreen(cx, &fx));
}

// ── Narrow panes (#730, #1583) ────────────────────────────────────────────

/// `PDF narrow pane stays usable docked right/top/bottom`: the page fits
/// a small window's dock centred, pages still turn, and a larger window
/// recentres it in its first frame.
#[gpui_kit::test]
fn a_narrow_pane_fits_the_page_and_recentres_on_resize(cx: &mut TestAppContext) {
    for dock in ["right", "top", "bottom"] {
        let fx = fixture(cx, LANDMARKS);
        gpui_kit::VisualTestContext::from_window(fx.handle, cx)
            .simulate_resize(size(px(800.), px(600.)));
        update_settings(cx, &fx, |s| {
            s.preview_pane_position = dock.into();
            s.preview_pane_width = 420.;
            s.preview_pane_height = 330.;
        });
        open(cx, &fx, 150.);
        assert_centred(cx, &fx, dock);
        let (page, viewport) = geometry(cx, &fx);
        assert!(
            page.size.width < viewport.size.width && page.size.height < viewport.size.height,
            "{dock}"
        );
        click(cx, &fx, "pdf-next");
        assert_eq!(colour(cx, &fx), Some(PURPLE), "{dock}");
        gpui_kit::VisualTestContext::from_window(fx.handle, cx)
            .simulate_resize(size(px(1100.), px(800.)));
        settle(cx, &fx);
        assert_centred(cx, &fx, &format!("{dock}, resized"));
    }
}

/// `PDF controls stay on one row`: at every dock width from the 160px
/// minimum and at 100% and 130%, the toolbar is one row inside its bar;
/// page navigation and fullscreen always show, the zoom group from the
/// 280px default.
#[gpui_kit::test]
fn the_toolbar_is_one_row_at_every_width(cx: &mut TestAppContext) {
    let fx = fixture(cx, LANDMARKS);
    open(cx, &fx, 100.);
    for app_zoom in [100., 130.] {
        for width in [160., 200., 240., 280., 320., 420.] {
            update_settings(cx, &fx, |s| {
                s.zoom_level = app_zoom;
                s.preview_pane_width = width;
            });
            let at = format!("{width}px at {app_zoom}%");
            let bar = bounds(cx, &fx, "pdf-controls");
            let mut shown = vec![
                "pdf-previous",
                "pdf-page-count",
                "pdf-next",
                "pdf-fullscreen",
            ];
            let zooms = ["pdf-zoom-out", "pdf-zoom", "pdf-zoom-in", "pdf-fit"];
            if width >= 280. {
                shown.extend(zooms);
            } else if width < 240. {
                for id in zooms {
                    assert!(!exists(cx, &fx, id), "{at}: {id} gives way");
                }
            }
            let centre = bar.center().y;
            for id in shown {
                let b = bounds(cx, &fx, id);
                assert!(b.size.width > px(0.), "{at}: {id} shows");
                assert!(
                    (f32::from(b.center().y - centre)).abs() < 4.,
                    "{at}: {id} on the one row"
                );
                assert!(
                    b.left() >= bar.left() - px(0.75) && b.right() <= bar.right() + px(0.75),
                    "{at}: {id} {b:?} inside {bar:?}"
                );
            }
            let fs = bounds(cx, &fx, "pdf-fullscreen");
            assert!(fs.right() <= bar.right(), "{at}: fullscreen never stranded");
        }
    }
}

// ── Lifetime ──────────────────────────────────────────────────────────────

/// `PDF delayed old bytes cannot replace a refreshed revision`: a read
/// of the file as it was, still running when the file changes, never
/// shows; the new revision does.
#[gpui_kit::test]
fn a_late_read_of_an_old_revision_never_shows(cx: &mut TestAppContext) {
    let gate: Arc<Mutex<Option<futures::channel::oneshot::Sender<()>>>> = Arc::default();
    let reads = Arc::new(Mutex::new(0));
    let fx = fixture_with(cx, LANDMARKS, |state| {
        let (gate, reads) = (gate.clone(), reads.clone());
        state.pdf_reader = Arc::new(move |path| {
            let n = {
                let mut r = reads.lock().unwrap();
                *r += 1;
                *r
            };
            let held = if n == 1 {
                let (tx, rx) = futures::channel::oneshot::channel();
                *gate.lock().unwrap() = Some(tx);
                Some(rx)
            } else {
                None
            };
            // The first read is the old revision: the fixture, late.
            Box::pin(async move {
                match held {
                    Some(rx) => {
                        rx.await.ok();
                        Ok(LANDMARKS.to_vec())
                    }
                    None => std::fs::read(explorer_gpui::domain::wire::native(&path))
                        .map_err(|e| e.to_string()),
                }
            })
        });
    });
    update_settings(cx, &fx, |s| s.zoom_level = 100.);
    select(cx, &fx, "re");
    lapse(cx, &fx);
    cx.simulate_keystrokes(fx.handle, "space");
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
            .unwrap();
    }
    assert_eq!(
        pdf(cx, &fx, |v| v.message()).as_deref(),
        Some("Loading PDF…")
    );
    // The file changes: a one-page document now.
    let one_page = one_page_pdf();
    fs::write(fx.root.join("report.pdf"), &one_page).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle_without_gate(cx, &fx);
    gate.lock().unwrap().take().map(|tx| tx.send(()));
    settle(cx, &fx);
    assert_eq!(page_count(cx, &fx), "1 / 1", "the new revision shows");
    assert_eq!(*reads.lock().unwrap(), 2);
}

/// Settles while the first, held read is still pending.
fn settle_without_gate(cx: &mut TestAppContext, fx: &Fixture) {
    for _ in 0..500 {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
                .unwrap();
        }
        if pdf(cx, fx, |v| v.page_count()) == 1 && pdf(cx, fx, |v| v.is_ready()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the new revision never showed");
}

/// The fixture's first page alone: its objects up to page one, with a
/// one-entry page tree.
fn one_page_pdf() -> Vec<u8> {
    let text = ascii();
    let kids = text.find("/Kids").expect("a page tree");
    let close = kids + text[kids..].find(']').unwrap();
    let first = text[kids..close]
        .trim_start_matches("/Kids")
        .trim()
        .trim_start_matches('[')
        .split(" R")
        .next()
        .unwrap()
        .trim()
        .to_string();
    let rebuilt = format!("{}/Kids [{} R]{}", &text[..kids], first, &text[close + 1..])
        .replace("/Count 3", "/Count 1");
    // xref offsets past the edit are stale: hayro rebuilds them.
    rebuilt.into_bytes()
}

// ── The native spec (`e2e-tauri/specs/pdf-preview.spec.ts`) ─────────────

/// `reaches off-screen corners, resets to fit, and navigates pages by
/// keyboard`: at 400% a drag can bring each corner of the page into view,
/// and no further than the margin.
#[gpui_kit::test]
fn every_corner_of_a_zoomed_page_is_reachable(cx: &mut TestAppContext) {
    let fx = fixture(cx, LANDMARKS);
    open(cx, &fx, 150.);
    zoom_to(cx, &fx, 400);
    let (_, viewport) = geometry(cx, &fx);
    let c = viewport.center();
    for _ in 0..15 {
        drag(cx, &fx, c, c + point(px(120.), px(120.)));
    }
    let (page, viewport) = geometry(cx, &fx);
    let inside = |p: Point<Pixels>| viewport.contains(&p);
    assert!(
        inside(page.origin + point(page.size.width * 0.1, page.size.height * 0.075)),
        "the top left corner shows: {page:?} in {viewport:?}"
    );
    assert!(
        page.left() <= viewport.left() + px(16. * 1.5 + 1.),
        "no further than the margin"
    );
    for _ in 0..30 {
        drag(cx, &fx, c, c - point(px(120.), px(120.)));
    }
    let (page, viewport) = geometry(cx, &fx);
    assert!(
        inside(page.origin + point(page.size.width * 0.9, page.size.height * 0.925)),
        "the bottom right corner shows: {page:?} in {viewport:?}"
    );
    click(cx, &fx, "pdf-fit");
    assert_centred(cx, &fx, "fit after panning");
    focus(cx, &fx, |v, w, cx| v.focus_viewport(w, cx));
    keys(cx, &fx, "pagedown");
    assert_eq!(colour(cx, &fx), Some(PURPLE));
    keys(cx, &fx, "end");
    assert_eq!(colour(cx, &fx), Some(ORANGE));
}

/// `navigates all mixed-size pages and internal links without changing
/// bytes`: previewing never writes the document.
#[gpui_kit::test]
fn previewing_every_page_leaves_the_file_unchanged(cx: &mut TestAppContext) {
    let fx = fixture(cx, LANDMARKS);
    open(cx, &fx, 150.);
    zoom_to(cx, &fx, 130);
    let internal = link_box(cx, &fx, "Go to page 2");
    click_at(cx, &fx, internal.center());
    assert_eq!(page_count(cx, &fx), "2 / 3");
    assert_eq!(colour(cx, &fx), Some(PURPLE));
    click(cx, &fx, "pdf-next");
    assert_eq!(colour(cx, &fx), Some(ORANGE));
    click(cx, &fx, "pdf-previous");
    click(cx, &fx, "pdf-previous");
    assert_eq!(colour(cx, &fx), Some(RED));
    assert_eq!(fs::read(fx.root.join("report.pdf")).unwrap(), LANDMARKS);
}

// ── Review round 1 (batch PV-a) ───────────────────────────────────────────

/// A one-page PDF `width` by `height` units, filled red, with a PDF comment
/// after its header carrying `fault` (a test fault, or nothing).
fn single_page_pdf(width: u32, height: u32, fault: &str) -> Vec<u8> {
    let content = format!("1 0 0 rg 0 0 {width} {height} re f\n");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Contents 4 0 R >>"),
        format!(
            "<< /Length {} >>\nstream\n{content}endstream",
            content.len()
        ),
    ];
    let mut pdf = format!("%PDF-1.7\n%{fault}\n");
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", i + 1));
    }
    let xref = pdf.len();
    pdf.push_str(&format!(
        "xref\n0 {}\n0000000000 65535 f \n",
        objects.len() + 1
    ));
    for offset in offsets {
        pdf.push_str(&format!("{offset:010} 00000 n \n"));
    }
    pdf.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
        objects.len() + 1
    ));
    pdf.into_bytes()
}

/// A page small enough that its zoomed scale passes what the helper draws
/// at (16 device pixels a unit) is drawn at the cap and shown magnified,
/// at 130% app zoom and at 800%.
#[gpui_kit::test]
fn a_tiny_page_draws_at_every_zoom(cx: &mut TestAppContext) {
    let fx = fixture(cx, &single_page_pdf(40, 50, ""));
    open(cx, &fx, 130.);
    assert_eq!(page_count(cx, &fx), "1 / 1");
    assert_eq!(colour(cx, &fx), Some(RED), "at fit");
    click(cx, &fx, "pdf-fullscreen");
    for _ in 0..70 {
        click(cx, &fx, "pdf-zoom-in");
    }
    assert_eq!(zoom(cx, &fx), "800%");
    assert_eq!(pdf(cx, &fx, |v| v.message()), None, "no error at 800%");
    assert!(pdf(cx, &fx, |v| v.is_ready()), "drawn at 800%");
    assert_eq!(colour(cx, &fx), Some(RED));
    let (w, h) = pdf(cx, &fx, |v| v.drawn_pixels()).unwrap();
    assert!(w <= 4096 && h <= 4096, "{w}x{h}");
    let page = bounds(cx, &fx, "pdf-page");
    assert!(
        f32::from(page.size.width) > w as f32,
        "the capped picture is shown magnified: {page:?} from {w}px"
    );
}

/// A page whose drawing failed recovers on Fit (or any zoom): the error
/// is cleared and the page asked for again.
#[gpui_kit::test]
fn fit_after_a_failed_page_draws_it(cx: &mut TestAppContext) {
    let fx = fixture(
        cx,
        &single_page_pdf(40, 50, "te-fault:page-error-once:tiny"),
    );
    update_settings(cx, &fx, |s| s.zoom_level = 130.);
    select(cx, &fx, "re");
    lapse(cx, &fx);
    keys(cx, &fx, "space");
    let message = pdf(cx, &fx, |v| v.message()).unwrap();
    assert!(message.starts_with("Cannot preview PDF: "), "{message}");
    click(cx, &fx, "pdf-fit");
    assert_eq!(pdf(cx, &fx, |v| v.message()), None);
    assert_eq!(colour(cx, &fx), Some(RED), "drawn after Fit");
}

/// A link the helper says goes to a page past the document's end is an
/// invalid destination, not the last page.
#[gpui_kit::test]
fn a_link_past_the_last_page_is_an_invalid_destination(cx: &mut TestAppContext) {
    let mut bytes = b"%PDF-1.7\n%te-fault:link-past-end".to_vec();
    bytes.extend(&LANDMARKS[8..]);
    let fx = fixture(cx, &bytes);
    open(cx, &fx, 100.);
    let link = bounds(cx, &fx, ("pdf-link", 0usize));
    click_at(cx, &fx, link.center());
    assert_eq!(page_count(cx, &fx), "1 / 3", "no page was selected");
    assert_eq!(
        pdf(cx, &fx, |v| v.message()).as_deref(),
        Some("Cannot preview PDF: Invalid PDF link destination.")
    );
}

/// The page drawn leaves GPUI's atlas once another file is shown.
#[gpui_kit::test]
fn a_page_leaves_the_atlas_when_another_file_is_shown(cx: &mut TestAppContext) {
    let fx = fixture(cx, LANDMARKS);
    open(cx, &fx, 100.0);
    let page = pdf(cx, &fx, |v| v.page_image()).expect("a page is drawn");
    let in_atlas =
        |cx: &mut TestAppContext| with_window(cx, &fx, |w, _| w.has_image_atlas_entry(&page));
    assert!(in_atlas(cx));
    select(cx, &fx, "z");
    assert!(viewer(cx, &fx).is_none(), "the PDF is gone");
    assert!(!in_atlas(cx), "its page left the atlas");
}

/// #2566: a page is drawn on the theme's background in its text colour, and
/// again when the theme changes.
#[gpui_kit::test]
fn a_page_takes_the_themes_colours(cx: &mut TestAppContext) {
    let blank = String::from_utf8(single_page_pdf(600, 800, ""))
        .unwrap()
        .replace("1 0 0 rg", "1 1 1 rg");
    let fx = fixture(cx, blank.as_bytes());
    open(cx, &fx, 100.);
    let mut papers = Vec::new();
    for theme in ["light", "dark"] {
        update_settings(cx, &fx, |s| s.theme = theme.into());
        let paper = cx.update(|cx| ui::theme::Tokens::get(cx).t.background);
        let seen = pdf(cx, &fx, |v| v.page_center_color()).unwrap();
        assert_eq!(seen[..3], [paper.0, paper.1, paper.2], "{theme}");
        papers.push(seen);
    }
    assert_ne!(papers[0], papers[1]);
}

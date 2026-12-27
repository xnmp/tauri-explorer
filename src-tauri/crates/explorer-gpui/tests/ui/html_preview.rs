//! Headless tests for the HTML preview (`e2e/html-preview.spec.ts`, #1332,
//! #1352, #1361, LB:html-preview-r1): HTML files in a temp dir, driven with
//! simulated input. Each test asserts what the preview shows: the page's
//! pixels as the helper laid it out with its CSS (the shell's own binary as
//! the helper, [`page_fixture`]), or without a helper the reader's text;
//! the zoom label, how wide the page is painted and where it scrolls.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use explorer_gpui::domain::html_zoom::Zoom;
use explorer_gpui::model::preview::{Loader, PreviewContent, PreviewSubject};
use explorer_gpui::model::svg_raster::{Helper, FAULTS_ENV};
use explorer_gpui::model::svg_worker::SvgWorker;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::preview::html::HtmlEngine;
use explorer_gpui::ui::preview::PreviewView;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::InputEvent as _;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Pixels, Point,
    TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

/// The spec's document: a stylesheet, a script that would escape its frame
/// and hang, a remote image and a link, and text far down.
fn document_source() -> String {
    format!(
        "<!doctype html><html><head><style>\nbody {{ margin: 24px; background: #f1f5f9; color: #16324f; font: 16px sans-serif; }}\nh1 {{ color: #156e63; }} .card {{ background: white; border-radius: 12px; padding: 20px; }}\n</style></head><body><div class=\"card\"><h1>Project overview</h1><p>A rendered HTML document.</p><ul><li>Design complete</li><li>Ready for review</li></ul></div>\n<script>parent.document.body.dataset.htmlEscaped = 'yes'; while(true) {{}}</script>\n<img src=\"https://example.invalid/preview-tracker\"><a href=\"https://example.invalid\" target=\"_top\">External link</a>\n{}<p>End of document</p></body></html>",
        "\n".repeat(220)
    )
}

/// A long paragraph: how it wraps shows whether the page reflowed.
fn wide_source() -> String {
    format!(
        "<!doctype html><html><body style=\"margin:0\"><h1>Quarterly report</h1><p>{}</p></body></html>",
        "Revenue grew in every region this quarter. ".repeat(40)
    )
}

/// #1361's responsive page: three cards a row at desktop widths, and a
/// `.wide-only` block (red here) past a 1500px breakpoint.
fn cards_source() -> String {
    let cards: String = (1..=6)
        .map(|n| format!("<section class=\"card\" style=\"height:200px;background:#e8eefc\">Card {n}</section>"))
        .collect();
    format!("<!doctype html><html><body style=\"margin:0;font:16px sans-serif\"><style>.wide-only{{display:none}}@media (min-width:1500px){{.wide-only{{display:block;height:40px;background:#ff0000}}}}</style><main style=\"max-width:1100px;margin:0 auto;padding:24px\"><h1>Shortlist</h1><div class=\"wide-only\"></div><div style=\"display:grid;grid-template-columns:repeat(auto-fill,minmax(320px,1fr));gap:16px\">{cards}</div>{}</main></body></html>", "<p>Paragraph text.</p>".repeat(60))
}

/// #1352's fixed-width desktop layout: a 1200px box, wider than a docked
/// pane.
fn box_source() -> String {
    "<!doctype html><html><body style=\"margin:0\"><div class=\"wide\" style=\"width:1200px;height:900px;background:#156e63\"><h1 style=\"color:white;margin:0;padding:24px\">Quarterly report</h1></div></body></html>".into()
}

/// LB:html-preview-r3's page: a link of each kind, one a line apart.
fn links_source() -> String {
    "<!doctype html><html><body style=\"margin:0;font:20px sans-serif\"><p style=\"margin:0\"><a href=\"https://example.test/web\">Web link</a></p><p style=\"margin:0\"><a href=\"javascript:alert(1)\">Script link</a></p><p style=\"margin:0\"><a href=\"docs/other.html\">Relative link</a></p><p style=\"margin:0\"><a href=\"mailto:a@example.test\">Mail link</a></p></body></html>".into()
}

/// Two lines of text at known places, 100px in from the page's edge.
fn text_source() -> String {
    "<!doctype html><html><body style=\"margin:0;font:20px sans-serif\"><p style=\"margin:0;padding-left:100px\">Alpha beta gamma delta</p><p style=\"margin:0;padding-left:100px\">Second line of the page, which runs on well past the drag</p></body></html>".into()
}

/// LB:html-preview-r3: a red header fixed to the viewport's top over a
/// green page 4000px tall, whose menu link is in the header.
fn fixed_source() -> String {
    "<!doctype html><html><body style=\"margin:0;font:20px sans-serif\"><div><header style=\"position:fixed;top:0;left:0;right:0;height:60px;background:#ff0000\"><a href=\"https://example.test/menu\" style=\"display:block;width:100px;height:30px\">Menu</a></header></div><div style=\"height:4000px;background:#00ff00\"></div></body></html>".into()
}

/// A link to a heading 700px down a 4000px page, and one to the top.
fn anchors_source() -> String {
    "<!doctype html><html><body style=\"margin:0;font:20px sans-serif\"><p style=\"margin:0;height:40px\"><a href=\"#section\">Jump</a></p><div style=\"height:660px\"></div><h2 id=\"section\" style=\"margin:0;height:40px\">Section</h2><div style=\"height:3300px\"></div><a href=\"#top\">Back</a></body></html>".into()
}

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    watcher: ManualWatcher,
    /// The URLs the default handler was asked to open.
    opened: Arc<Mutex<Vec<String>>>,
}

/// Without a helper: every page job fails at once and the reader shows
/// the document's text (its geometry is the same as the page's).
fn fixture(cx: &mut TestAppContext, width: f32) -> Fixture {
    fixture_with(cx, width, SvgWorker::new(None))
}

/// The shell's own binary as the helper, Blitz laying pages out.
fn page_fixture(cx: &mut TestAppContext, width: f32) -> Fixture {
    page_fixture_with(cx, width, explorer_gpui::model::svg_worker::DEADLINE)
}

fn page_fixture_with(cx: &mut TestAppContext, width: f32, deadline: Duration) -> Fixture {
    let scratch = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))
        .unwrap()
        .keep();
    let helper = Helper::at(env!("CARGO_BIN_EXE_explorer-gpui")).with_env(FAULTS_ENV, scratch);
    fixture_with(cx, width, SvgWorker::with_deadline(Some(helper), deadline))
}

fn fixture_with(cx: &mut TestAppContext, width: f32, svg: SvgWorker) -> Fixture {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::write(root.join("page.html"), document_source()).unwrap();
    fs::write(root.join("page.HTM"), document_source()).unwrap();
    fs::write(root.join("source.txt"), "<h1>Keep this as source</h1>").unwrap();
    fs::write(root.join("wide.html"), wide_source()).unwrap();
    fs::write(root.join("slow.html"), "<h1>Obsolete preview</h1>").unwrap();
    fs::write(root.join("cards.html"), cards_source()).unwrap();
    fs::write(root.join("box.html"), box_source()).unwrap();
    fs::write(root.join("links.html"), links_source()).unwrap();
    fs::write(root.join("text.html"), text_source()).unwrap();
    fs::write(root.join("fixed.html"), fixed_source()).unwrap();
    fs::write(root.join("anchors.html"), anchors_source()).unwrap();
    fs::write(
        root.join("hang.html"),
        "<!doctype html><p>Hung page</p><!--te-fault:hang-->",
    )
    .unwrap();
    let lines: String = (0..300).map(|i| format!("<p>Line {i}</p>")).collect();
    fs::write(
        root.join("tall.html"),
        format!("<!doctype html><html><body>{lines}</body></html>"),
    )
    .unwrap();
    let start = explorer_gpui::domain::wire::to_wire(&root);
    let watcher = ManualWatcher::default();
    let opened = Arc::new(Mutex::new(Vec::new()));
    let handle_opened = opened.clone();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        state.svg = Arc::new(svg);
        state.pdf_links = Arc::new(move |url| {
            handle_opened.lock().unwrap().push(url);
            Box::pin(async { Ok(()) })
        });
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(width), px(800.)),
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

/// Runs the scheduler and draws until the preview has loaded and its page
/// job (a child process, in real time) has answered.
fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    for _ in 0..2000 {
        for _ in 0..4 {
            cx.run_until_parked();
            cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
                .unwrap();
        }
        // A held load is the test's to release: only the page job waits.
        let busy =
            preview(cx, fx, |p| !p.html_idle()) || !cx.read(|cx| AppState::get(cx).svg.is_idle());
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

fn show_preview(cx: &mut TestAppContext, fx: &Fixture) {
    if !shown(cx, fx, "preview-pane") {
        keys(cx, fx, "space");
    }
}

fn shown(cx: &mut TestAppContext, fx: &Fixture, id: &'static str) -> bool {
    with_window(cx, fx, |w, _| w.try_find(id).is_some())
}

fn bounds(cx: &mut TestAppContext, fx: &Fixture, id: &'static str) -> Bounds<Pixels> {
    with_window(cx, fx, |w, _| w.find(id).bounds())
}

fn texts(cx: &mut TestAppContext, fx: &Fixture) -> String {
    with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible())
            .map(|t| t.text().to_string())
            .collect::<Vec<_>>()
            .join("\n")
    })
}

fn label(cx: &mut TestAppContext, fx: &Fixture) -> i32 {
    let text = with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|t| t.visible() && t.text().ends_with('%') && t.text().len() <= 5)
            .map(|t| t.text().to_string())
            .expect("the magnification")
    });
    text.trim_end_matches('%').parse().unwrap()
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: &'static str) {
    with_window(cx, fx, |w, cx| w.click(id, cx));
    settle(cx, fx);
}

/// Clicks a file's row, as the spec does after using the controls.
fn click_row(cx: &mut TestAppContext, fx: &Fixture, name: &str) {
    let id = format!(
        "entry-{}",
        explorer_gpui::domain::wire::to_wire(&fx.root.join(name))
    );
    with_window(cx, fx, |w, cx| {
        w.click(gpui_kit::SharedString::from(id), cx)
    });
    lapse(cx, fx);
}

/// The viewport's horizontal scroll range and offset.
fn scroll(cx: &mut TestAppContext, fx: &Fixture) -> (f32, f32) {
    let viewport = bounds(cx, fx, "html-viewport");
    let canvas = bounds(cx, fx, "html-canvas");
    let range = f32::from(canvas.size.width - viewport.size.width).max(0.);
    let offset = f32::from(viewport.left() - canvas.left());
    (range, offset)
}

/// The wrapped paragraph's height per pixel of text size: its line count.
fn paragraph_lines(cx: &mut TestAppContext, fx: &Fixture) -> f32 {
    with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|t| t.text().starts_with("Revenue grew"))
            .map(|t| f32::from(t.bounds().size.height))
            .expect("the paragraph")
    })
}

#[gpui_kit::test]
fn html_renders_as_a_document_and_text_files_stay_source(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    show_preview(cx, &fx);
    for prefix in ["page.h", "page.H"] {
        select(cx, &fx, prefix);
        assert!(
            shown(cx, &fx, "html-viewport"),
            "{prefix}: an HTML document"
        );
        assert!(!shown(cx, &fx, "preview-text"), "{prefix}: not its source");
        let text = texts(cx, &fx);
        assert!(text.contains("Project overview"), "{text}");
        assert!(text.contains("Design complete"), "{text}");
        // No 200-line cap: the text after 220 source lines is the page's.
        let whole = preview(cx, &fx, |p| match p.content() {
            PreviewContent::Html { source } => source.contains("End of document"),
            _ => false,
        });
        assert!(whole, "{prefix}: the whole document");
        assert!(
            !text.contains("parent.document") && !text.contains("background: #f1f5f9"),
            "neither the script nor the stylesheet shows as text: {text}"
        );
    }
    select(cx, &fx, "so");
    assert!(texts(cx, &fx).contains("<h1>Keep this as source</h1>"));
    assert!(!shown(cx, &fx, "html-viewport"));
}

/// Holds preview loads open while `hold` is set.
#[derive(Default)]
struct HeldLoads {
    hold: AtomicBool,
    waiting: Mutex<Vec<futures::channel::oneshot::Sender<()>>>,
}

struct Holding(Arc<HeldLoads>);

impl Loader for Holding {
    fn load(&self, subject: PreviewSubject) -> futures::future::BoxFuture<'static, PreviewContent> {
        let (tx, rx) = futures::channel::oneshot::channel();
        if self.0.hold.load(Ordering::SeqCst) && subject.path.ends_with("slow.html") {
            self.0.waiting.lock().unwrap().push(tx);
        } else {
            drop(tx);
        }
        Box::pin(async move {
            let _ = rx.await;
            explorer_gpui::model::preview::load(&subject)
        })
    }
}

impl HeldLoads {
    fn release(&self) {
        for tx in self.waiting.lock().unwrap().drain(..) {
            let _ = tx.send(());
        }
    }
}

#[gpui_kit::test]
fn selection_and_navigation_proceed_while_an_html_read_is_pending(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    let held = Arc::new(HeldLoads::default());
    let loader = Holding(held.clone());
    cx.update(|cx| cx.global_mut::<AppState>().preview_loader = Arc::new(loader));
    held.hold.store(true, Ordering::SeqCst);
    show_preview(cx, &fx);
    select(cx, &fx, "sl");
    assert!(preview(cx, &fx, |p| p.is_loading()), "the read is pending");
    select(cx, &fx, "so");
    assert!(texts(cx, &fx).contains("<h1>Keep this as source</h1>"));
    held.release();
    settle(cx, &fx);
    assert!(texts(cx, &fx).contains("<h1>Keep this as source</h1>"));
    assert!(!texts(cx, &fx).contains("Obsolete preview"));
    select(cx, &fx, "sl");
    assert!(preview(cx, &fx, |p| p.is_loading()));
    keys(cx, &fx, "ctrl-alt-up");
    held.release();
    settle(cx, &fx);
    assert!(
        !shown(cx, &fx, "html-viewport"),
        "the late read shows nothing"
    );
    assert!(!texts(cx, &fx).contains("Obsolete preview"));
}

/// TEXT-O1: the toolbar's Fit / 100% are `<button>`s: the UA stylesheet's
/// `letter-spacing: normal`, not the body's -0.01em.
#[gpui_kit::test]
fn toolbar_text_buttons_have_form_control_tracking(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    show_preview(cx, &fx);
    select(cx, &fx, "wi");
    for label in ["Fit", "100%"] {
        let (painted, webkit) = common::form_control_text_widths(cx, fx.handle, |t| t == label);
        assert!(
            (painted - webkit).abs() < 0.01,
            "TEXT-O1 HTML toolbar {label}: {painted} vs WebKit's {webkit}"
        );
    }
}

#[gpui_kit::test]
fn wide_documents_fit_by_default_and_zoom_on_request(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    show_preview(cx, &fx);
    select(cx, &fx, "wi");
    assert!(texts(cx, &fx).contains("Quarterly report"));
    let viewport = bounds(cx, &fx, "html-viewport");
    assert!(viewport.size.width < px(1280.));
    // Fit: the whole desktop page is painted inside the pane.
    let fit_canvas = bounds(cx, &fx, "html-canvas").size.width;
    assert!(fit_canvas <= viewport.size.width + px(1.));
    assert!(fit_canvas > viewport.size.width * 0.8);
    let fit = label(cx, &fx);
    assert!(fit < 100, "{fit}%");
    assert_eq!(preview(cx, &fx, |p| p.html_zoom().0), Zoom::Fit);

    click(cx, &fx, "html-zoom-in");
    assert!(label(cx, &fx) > fit);
    assert!(bounds(cx, &fx, "html-canvas").size.width > fit_canvas);

    // 100%: one CSS pixel per pixel; the page overflows and scrolls
    // sideways, while the page stays exactly as tall as the viewport.
    click(cx, &fx, "html-actual");
    assert_eq!(label(cx, &fx), 100);
    assert!((f32::from(bounds(cx, &fx, "html-canvas").size.width) - 1280.).abs() <= 1.);
    let (range100, _) = scroll(cx, &fx);
    assert!(range100 > 1280. - f32::from(viewport.size.width) - 2.);
    let page = bounds(cx, &fx, "preview-html");
    assert!((page.size.height - viewport.size.height).abs() < px(2.));
    let (_, before) = scroll(cx, &fx);
    let at = viewport.origin + point(px(20.), px(20.));
    for event in [
        gpui_kit::MouseMoveEvent {
            position: at,
            pressed_button: None,
            modifiers: Default::default(),
        }
        .to_platform_input(),
        gpui_kit::ScrollEvent {
            position: at,
            delta: gpui_kit::ScrollDelta::Pixels(point(px(-300.), px(0.))),
            modifiers: Default::default(),
            touch_phase: gpui_kit::TouchPhase::Moved,
            source: Default::default(),
        }
        .to_platform_input(),
    ] {
        with_window(cx, &fx, |w, cx| {
            w.dispatch_event(event, cx);
        });
        settle(cx, &fx);
    }
    let (_, after) = scroll(cx, &fx);
    assert!(
        after > before + 50.,
        "a sideways wheel scrolls: {before} → {after}"
    );

    // A watcher reload of the same document keeps the chosen zoom.
    fs::write(fx.root.join("wide.html"), wide_source() + "\n").unwrap();
    fx.watcher.changed(&fx.root);
    lapse(cx, &fx);
    assert!(texts(cx, &fx).contains("Quarterly report"));
    assert_eq!(label(cx, &fx), 100);

    // Zooming out reveals more of the page: the scroll range shrinks.
    click(cx, &fx, "html-zoom-out");
    assert!(scroll(cx, &fx).0 < range100 - 50.);
    click(cx, &fx, "html-fit");
    assert_eq!(label(cx, &fx), fit);
    assert!(scroll(cx, &fx).0 <= 1.);

    // A newly selected document starts at Fit again.
    click(cx, &fx, "html-actual");
    click_row(cx, &fx, "page.html");
    assert!(texts(cx, &fx).contains("Project overview"));
    click_row(cx, &fx, "wide.html");
    assert_eq!(label(cx, &fx), fit);
}

#[gpui_kit::test]
fn zoom_magnifies_the_page_without_reflowing_it(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    show_preview(cx, &fx);
    select(cx, &fx, "wi");
    let scale = |cx: &mut TestAppContext, fx: &Fixture| label(cx, fx) as f32 / 100.;
    let lines = |cx: &mut TestAppContext, fx: &Fixture| paragraph_lines(cx, fx) / scale(cx, fx);
    let at_fit = lines(cx, &fx);
    for step in [
        "html-actual",
        "html-zoom-out",
        "html-zoom-out",
        "html-zoom-in",
        "html-zoom-in",
    ] {
        click(cx, &fx, step);
        let now = lines(cx, &fx);
        assert!(
            (now - at_fit).abs() / at_fit < 0.08,
            "after {step} ({}%): {now} against {at_fit}",
            label(cx, &fx)
        );
    }
}

#[gpui_kit::test]
fn zooming_in_keeps_the_visible_centre(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    show_preview(cx, &fx);
    select(cx, &fx, "wi");
    click(cx, &fx, "html-actual");
    let viewport = bounds(cx, &fx, "html-viewport");
    let canvas = bounds(cx, &fx, "html-canvas");
    let (_, offset) = scroll(cx, &fx);
    // Fit showed the whole page, so its centre is the page's centre.
    let centre = offset + f32::from(viewport.size.width) / 2.;
    assert!(
        (centre - f32::from(canvas.size.width) / 2.).abs() < 3.,
        "{centre} in {canvas:?}"
    );
}

#[gpui_kit::test]
fn fullscreen_shows_the_page_at_the_window_width(cx: &mut TestAppContext) {
    let fx = fixture(cx, 2200.);
    show_preview(cx, &fx);
    select(cx, &fx, "wi");
    assert!(with_window(cx, &fx, |w, _| w
        .try_find("html-fullscreen")
        .is_some_and(|e| e.label() == Some("View HTML fullscreen"))));
    click(cx, &fx, "html-fullscreen");
    assert!(preview(cx, &fx, |p| p.is_fullscreen()));
    let viewport = bounds(cx, &fx, "html-viewport");
    assert!(viewport.size.width > px(1500.));
    assert_eq!(label(cx, &fx), 100, "Fit never magnifies");
    // Wider than the desktop page: laid out at the pane's own width.
    assert!(scroll(cx, &fx).0 <= 1.);
    while label(cx, &fx) != 200 {
        click(cx, &fx, "html-zoom-in");
    }
    let (range, _) = scroll(cx, &fx);
    let ratio = (range + f32::from(viewport.size.width)) / f32::from(viewport.size.width);
    assert!(
        (ratio - 2.).abs() < 0.05,
        "the same layout, twice as wide: {ratio}"
    );
    click(cx, &fx, "html-fullscreen");
    assert!(!preview(cx, &fx, |p| p.is_fullscreen()));
}

// ── Review round 1 (batch PV-a) ───────────────────────────────────────────

/// The number of the `Line N` paragraph at the page's visible centre.
fn line_at_centre(cx: &mut TestAppContext, fx: &Fixture) -> i32 {
    let page = bounds(cx, fx, "preview-html");
    let y = page.center().y;
    with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.text().starts_with("Line "))
            .min_by_key(|t| (f32::from((t.bounds().center().y - y).abs()) * 100.) as i64)
            .and_then(|t| t.text()[5..].trim().parse().ok())
            .expect("a line at the centre")
    })
}

/// Scrolls the page down by `dy` pixels with the wheel over it.
fn wheel_down(cx: &mut TestAppContext, fx: &Fixture, dy: f32) {
    let at = bounds(cx, fx, "preview-html").center();
    for event in [
        gpui_kit::MouseMoveEvent {
            position: at,
            pressed_button: None,
            modifiers: Default::default(),
        }
        .to_platform_input(),
        gpui_kit::ScrollEvent {
            position: at,
            delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-dy))),
            modifiers: Default::default(),
            touch_phase: gpui_kit::TouchPhase::Moved,
            source: Default::default(),
        }
        .to_platform_input(),
    ] {
        cx.update_window(fx.handle, |_, w, cx| {
            w.dispatch_event(event, cx);
        })
        .unwrap();
        settle(cx, fx);
    }
}

/// Zooming from the middle of a long page keeps the line at the visible
/// centre there, as the WebView's scaled frame does (#1361).
#[gpui_kit::test]
fn zooming_keeps_the_line_at_the_visible_centre(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    show_preview(cx, &fx);
    select(cx, &fx, "t");
    wheel_down(cx, &fx, 1500.);
    let before = line_at_centre(cx, &fx);
    assert!(before > 20, "scrolled into the document: line {before}");
    for (control, what) in [
        ("html-zoom-in", "zoomed in"),
        ("html-actual", "at 100%"),
        ("html-zoom-out", "zoomed out"),
        ("html-fit", "back at Fit"),
    ] {
        click(cx, &fx, control);
        let after = line_at_centre(cx, &fx);
        assert!(
            (after - before).abs() <= 1,
            "{what}: line {after}, was {before}"
        );
    }
}

/// The bar's buttons take the keyboard: Enter and Space press the
/// focused one, as a `<button>` does, and nothing else sees the key.
#[gpui_kit::test]
fn the_zoom_bar_buttons_work_from_the_keyboard(cx: &mut TestAppContext) {
    use explorer_gpui::ui::preview::html::HtmlControl;
    let fx = fixture(cx, 1200.);
    show_preview(cx, &fx);
    select(cx, &fx, "wi");
    let fit = label(cx, &fx);
    let focus = |cx: &mut TestAppContext, control| {
        let preview = fx.ws.read_with(cx, |ws, _| ws.preview().clone());
        with_window(cx, &fx, |w, cx| {
            preview.update(cx, |p, cx| p.focus_html_control(control, w, cx))
        });
        settle(cx, &fx);
    };
    focus(cx, HtmlControl::ZoomIn);
    assert!(
        with_window(cx, &fx, |w, cx| fx
            .ws
            .read(cx)
            .preview()
            .read(cx)
            .html_control_focused(w)),
        "the button holds the keyboard"
    );
    keys(cx, &fx, "enter");
    let once = label(cx, &fx);
    assert!(once > fit, "Enter pressed it: {fit}% to {once}%");
    key_event(cx, &fx, false, "enter", false);
    assert_eq!(label(cx, &fx), once, "Enter's release presses nothing");
    // Space presses once, on its release, however long it is held.
    key_event(cx, &fx, true, "space", false);
    key_event(cx, &fx, true, "space", true);
    assert_eq!(label(cx, &fx), once, "Space's press only arms it");
    key_event(cx, &fx, false, "space", false);
    let twice = label(cx, &fx);
    assert!(twice > once, "and Space's release");
    key_event(cx, &fx, false, "space", false);
    assert_eq!(label(cx, &fx), twice, "once");
    assert!(
        shown(cx, &fx, "preview-pane"),
        "Space did not close the preview"
    );
    focus(cx, HtmlControl::Fit);
    keys(cx, &fx, "enter");
    assert_eq!(label(cx, &fx), fit, "Fit from the keyboard");
}

/// Review round 5: Space armed on Zoom In, focus away and back, then its
/// release presses nothing (the button left `:active` on the blur;
/// `ButtonKeys::focus`).
#[gpui_kit::test]
fn a_space_armed_on_a_blurred_zoom_button_presses_nothing(cx: &mut TestAppContext) {
    use explorer_gpui::ui::preview::html::HtmlControl;
    let fx = fixture(cx, 1200.);
    show_preview(cx, &fx);
    select(cx, &fx, "wi");
    let fit = label(cx, &fx);
    let focus = |cx: &mut TestAppContext, control| {
        let preview = fx.ws.read_with(cx, |ws, _| ws.preview().clone());
        with_window(cx, &fx, |w, cx| {
            preview.update(cx, |p, cx| p.focus_html_control(control, w, cx))
        });
        settle(cx, &fx);
    };
    focus(cx, HtmlControl::ZoomIn);
    key_event(cx, &fx, true, "space", false);
    focus(cx, HtmlControl::Fit);
    focus(cx, HtmlControl::ZoomIn);
    key_event(cx, &fx, false, "space", false);
    assert_eq!(label(cx, &fx), fit, "the blur disarmed Zoom In");
    key_event(cx, &fx, true, "space", false);
    key_event(cx, &fx, false, "space", false);
    assert!(label(cx, &fx) > fit, "a fresh Space presses it");
}

// ── The helper's page: CSS layout (LB:html-preview-r1, batch PV-a2) ───────

/// The page's pixel (RGB) at `(x, y)` CSS pixels, if a tile holds it.
fn pixel(cx: &mut TestAppContext, fx: &Fixture, x: f32, y: f32) -> Option<[u8; 3]> {
    preview(cx, fx, |p| p.html_pixel(x, y)).map(|p| [p[0], p[1], p[2]])
}

/// The runs of `rgb` along the CSS row `y`, `0..width` CSS pixels.
fn runs(cx: &mut TestAppContext, fx: &Fixture, y: f32, width: u32, rgb: [u8; 3]) -> (usize, usize) {
    let (mut runs, mut wide, mut inside) = (0, 0, false);
    for x in 0..width {
        let hit = pixel(cx, fx, x as f32 + 0.5, y) == Some(rgb);
        if hit {
            wide += 1;
            if !inside {
                runs += 1;
            }
        }
        inside = hit;
    }
    (runs, wide)
}

/// The spec's page laid out with its stylesheet: the body's background,
/// the white card, the `h1` in `rgb(21, 110, 99)`; the script never ran and
/// nothing was fetched (`model::html_raster` tests those at the child).
/// A text file next to it stays its source.
#[gpui_kit::test]
fn the_page_is_laid_out_with_its_stylesheet(cx: &mut TestAppContext) {
    let fx = page_fixture(cx, 1200.);
    show_preview(cx, &fx);
    select(cx, &fx, "page.h");
    let page = preview(cx, &fx, |p| p.html_page());
    assert_eq!(page.engine, HtmlEngine::Page, "{page:?}");
    assert!(!page.tiles.is_empty());
    assert!(shown(cx, &fx, "html-page"));
    // `body { margin: 24px; background: #f1f5f9 }`, `.card { background: white }`.
    assert_eq!(pixel(cx, &fx, 4., 4.), Some([0xf1, 0xf5, 0xf9]));
    assert_eq!(pixel(cx, &fx, 640., 30.), Some([255, 255, 255]));
    let heading = (40..100)
        .map(|y| runs(cx, &fx, y as f32, 400, [0x15, 0x6e, 0x63]).1)
        .sum::<usize>();
    assert!(heading > 50, "the h1 in rgb(21, 110, 99): {heading} pixels");
    // The page's tiles are pictures: the stylesheet and script are not
    // text anywhere.
    let text = texts(cx, &fx);
    assert!(!text.contains("parent.document") && !text.contains("#f1f5f9"));
    select(cx, &fx, "so");
    assert!(texts(cx, &fx).contains("<h1>Keep this as source</h1>"));
    assert!(!shown(cx, &fx, "html-viewport"));
}

/// #1352: the 1200px box is 1200 CSS pixels of a page laid out 1280
/// wide, at Fit in a docked pane and at 100%.
#[gpui_kit::test]
fn a_fixed_width_box_keeps_its_css_width_at_every_zoom(cx: &mut TestAppContext) {
    let fx = page_fixture(cx, 1200.);
    show_preview(cx, &fx);
    select(cx, &fx, "bo");
    let fit = preview(cx, &fx, |p| p.html_page());
    assert_eq!(fit.engine, HtmlEngine::Page);
    assert_eq!(fit.paint.unwrap().width, 1280, "the desktop layout");
    let (count, wide) = runs(cx, &fx, 400., 1280, [0x15, 0x6e, 0x63]);
    assert_eq!(count, 1);
    assert!((1195..=1205).contains(&wide), "{wide} CSS pixels at Fit");
    click(cx, &fx, "html-actual");
    let actual = preview(cx, &fx, |p| p.html_page());
    assert_eq!(actual.paint.unwrap().width, 1280, "zoom never reflows");
    assert!(actual.paint.unwrap().scale > fit.paint.unwrap().scale);
    let (_, wide) = runs(cx, &fx, 400., 1280, [0x15, 0x6e, 0x63]);
    assert!((1195..=1205).contains(&wide), "{wide} CSS pixels at 100%");
}

/// #1361: the responsive grid keeps three cards a row at Fit, 100% and
/// smaller zooms and at 140% interface zoom (the layout never reflows),
/// and the 1500px breakpoint stays off in a docked pane.
#[gpui_kit::test]
fn the_responsive_grid_keeps_three_cards_a_row_at_every_zoom(cx: &mut TestAppContext) {
    let fx = page_fixture(cx, 1200.);
    show_preview(cx, &fx);
    select(cx, &fx, "ca");
    let card = [0xe8, 0xee, 0xfc];
    // 24px padding, the h1, then the first row of 200px cards.
    let row = |cx: &mut TestAppContext| {
        let y = (60..400)
            .map(|y| y as f32)
            .find(|y| pixel(cx, &fx, 640., *y) == Some(card) || runs(cx, &fx, *y, 1280, card).0 > 0)
            .expect("a row of cards");
        runs(cx, &fx, y + 20., 1280, card).0
    };
    assert_eq!(row(cx), 3, "Fit");
    for step in ["html-actual", "html-zoom-out", "html-zoom-out"] {
        click(cx, &fx, step);
        assert_eq!(
            preview(cx, &fx, |p| p.html_page()).paint.unwrap().width,
            1280
        );
        assert_eq!(row(cx), 3, "after {step}");
    }
    // #2146 (2): the interface zoom scales the paint, never the layout
    // (WebKit laid the WebView's frame out 1792px wide at 140%).
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 140.));
    settle(cx, &fx);
    assert_eq!(
        preview(cx, &fx, |p| p.html_page()).paint.unwrap().width,
        1280,
        "at 140% interface zoom"
    );
    assert_eq!(row(cx), 3, "at 140% interface zoom");
    let red = (0..200).any(|y| runs(cx, &fx, y as f32, 1280, [255, 0, 0]).0 > 0);
    assert!(!red, "no wide layout in a docked pane");
}

/// #1361: fullscreen in a wide window lays the page out past the 1500px
/// breakpoint, and zooming in magnifies that layout rather than reflowing
/// it to a narrower one.
#[gpui_kit::test]
fn a_wide_pane_keeps_its_breakpoint_when_zoomed_in(cx: &mut TestAppContext) {
    let fx = page_fixture(cx, 2200.);
    show_preview(cx, &fx);
    select(cx, &fx, "ca");
    click(cx, &fx, "html-fullscreen");
    let wide_only = |cx: &mut TestAppContext| {
        let width = preview(cx, &fx, |p| p.html_page()).paint.unwrap().width;
        (0..200).any(|y| runs(cx, &fx, y as f32, width, [255, 0, 0]).0 > 0)
    };
    let laid_out = preview(cx, &fx, |p| p.html_page()).paint.unwrap();
    assert!(laid_out.width > 1500, "{laid_out:?}");
    assert!(wide_only(cx), ".wide-only shows past 1500px");
    while label(cx, &fx) != 200 {
        click(cx, &fx, "html-zoom-in");
    }
    let zoomed = preview(cx, &fx, |p| p.html_page()).paint.unwrap();
    assert_eq!(zoomed.width, laid_out.width, "the same layout");
    assert!(wide_only(cx), "still the wide layout, magnified");
}

/// A long page costs what is on screen: the tiles held are those near the
/// view, the next ones are drawn as it scrolls, and the old paint's tiles
/// go once a zoom's cover the view.
#[gpui_kit::test]
fn a_long_page_draws_the_tiles_near_the_view(cx: &mut TestAppContext) {
    let fx = page_fixture(cx, 1200.);
    show_preview(cx, &fx);
    select(cx, &fx, "ta");
    let page = preview(cx, &fx, |p| p.html_page());
    assert_eq!(page.engine, HtmlEngine::Page);
    let paint = page.paint.unwrap();
    let height = page.height.unwrap();
    let (_, rows) = paint.grid(height);
    let deepest = |page: &explorer_gpui::ui::preview::html::HtmlPageInfo| {
        page.tiles.iter().map(|(t, _)| t.row).max().unwrap()
    };
    assert!(rows > 3, "a page of {rows} rows");
    assert!(
        deepest(&page) < rows - 1,
        "the bottom is not drawn yet: {page:?}"
    );
    click(cx, &fx, "html-actual");
    let zoomed = preview(cx, &fx, |p| p.html_page());
    assert!(zoomed.paint.unwrap().scale > paint.scale);
    assert_eq!(
        zoomed.stale, 0,
        "Fit's tiles went once 100%'s covered the view"
    );
    // Down the page a screen at a time, to the end (the test window takes
    // only the first wheel over the page, so the offset is set as the
    // wheel sets it).
    let mut top = 0.;
    while top < height {
        top += 500.;
        fx.ws.update(cx, |ws, cx| {
            ws.preview().update(cx, |p, cx| p.scroll_html_page(top, cx))
        });
        settle(cx, &fx);
    }
    let page = preview(cx, &fx, |p| p.html_page());
    let paint = page.paint.unwrap();
    let (_, rows) = paint.grid(page.height.unwrap());
    assert_eq!(deepest(&page), rows - 1, "scrolled to the end: {page:?}");
    // Every row was drawn on the way down, but no more than the cap stay:
    // the farthest from the view went.
    assert!(
        page.tiles.len() <= explorer_gpui::domain::html_tiles::MAX_HELD,
        "{} tiles held",
        page.tiles.len()
    );
    assert!(
        !page.tiles.iter().any(|(t, _)| t.row == 0),
        "the top went: {page:?}"
    );
}

/// A page's tiles leave GPUI's atlas, and the preview lets go of them, as
/// soon as it is not shown: another file selected or the preview hidden
/// (a hidden preview is not drawn, so its render cannot).
#[gpui_kit::test]
fn an_html_pages_tiles_leave_the_atlas_when_it_goes(cx: &mut TestAppContext) {
    let fx = page_fixture(cx, 1200.);
    for leave in ["another file", "the preview hidden"] {
        show_preview(cx, &fx);
        select(cx, &fx, "ta");
        let tiles = preview(cx, &fx, |p| p.html_tile_images());
        assert!(!tiles.is_empty(), "{leave}: the page is drawn");
        let in_atlas = |cx: &mut TestAppContext| {
            tiles
                .iter()
                .filter(|t| with_window(cx, &fx, |w, _| w.has_image_atlas_entry(t)))
                .count()
        };
        assert_eq!(in_atlas(cx), tiles.len(), "{leave}: in the atlas");
        if leave == "another file" {
            select(cx, &fx, "so");
            assert!(texts(cx, &fx).contains("Keep this as source"));
        } else {
            keys(cx, &fx, "space");
            assert!(!shown(cx, &fx, "preview-pane"));
        }
        assert!(
            preview(cx, &fx, |p| p.html_tile_images()).is_empty(),
            "{leave}: none held"
        );
        assert_eq!(in_atlas(cx), 0, "{leave}: the tiles left the atlas");
        assert!(preview(cx, &fx, |p| p.html_idle()));
    }
}

/// A reload of the shown page (the file rewritten) keeps drawing the old
/// tiles until the new page's land: no frame is blank in between.
#[gpui_kit::test]
fn reloading_a_page_keeps_its_tiles_until_the_new_ones_land(cx: &mut TestAppContext) {
    let fx = page_fixture(cx, 1200.);
    show_preview(cx, &fx);
    select(cx, &fx, "ta");
    assert_eq!(preview(cx, &fx, |p| p.html_page()).engine, HtmlEngine::Page);
    let red = |cx: &mut TestAppContext| {
        preview(cx, &fx, |p| p.html_pixel(4., 4.)) == Some([255, 0, 0, 255])
    };
    assert!(!red(cx));
    let lines: String = (0..300).map(|i| format!("<p>Line {i}</p>")).collect();
    fs::write(
        fx.root.join("tall.html"),
        format!("<!doctype html><html><body style=\"background:#ff0000\">{lines}</body></html>"),
    )
    .unwrap();
    fx.watcher.changed(&fx.root);
    for frame in 0..3000 {
        cx.executor().advance_clock(Duration::from_millis(20));
        cx.run_until_parked();
        cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
            .unwrap();
        let held = preview(cx, &fx, |p| p.html_tile_images().len());
        assert!(held > 0, "frame {frame} draws no tiles");
        if red(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the rewritten page never landed");
}

/// Draws `n` frames without waiting for the page job (which `settle` does).
fn frames(cx: &mut TestAppContext, fx: &Fixture, n: usize) {
    for _ in 0..n {
        cx.run_until_parked();
        cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
            .unwrap();
    }
}

fn document_child(cx: &mut TestAppContext) -> Option<u32> {
    cx.read(|cx| {
        AppState::get(cx)
            .svg
            .child_in(explorer_gpui::model::svg_worker::Lane::Document)
    })
}

/// A zoom while the helper still lays a page out does not restart its job
/// (and its deadline, holding the shared Document lane for PDF pages and
/// math): the job goes on, and the latest zoom is asked for once it lands.
#[gpui_kit::test]
fn a_zoom_does_not_restart_a_pending_page(cx: &mut TestAppContext) {
    let fx = page_fixture_with(cx, 1200., Duration::from_secs(2));
    show_preview(cx, &fx);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.simulate_keystrokes(fx.handle, "h a");
    cx.executor().advance_clock(Duration::from_secs(1));
    let mut pid = None;
    for _ in 0..500 {
        frames(cx, &fx, 1);
        pid = document_child(cx);
        if pid.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let pid = pid.expect("the page's job started");
    for id in ["html-actual", "html-zoom-in", "html-fit"] {
        with_window(cx, &fx, |w, cx| w.click(id, cx));
        frames(cx, &fx, 4);
        assert_eq!(document_child(cx), Some(pid), "{id}: the same job goes on");
    }
    settle(cx, &fx);
    assert_eq!(
        preview(cx, &fx, |p| p.html_page()).engine,
        HtmlEngine::Reader
    );
    let timeouts = cx.read(|cx| AppState::get(cx).svg.outcomes());
    assert_eq!(
        timeouts
            .iter()
            .filter(|o| **o == explorer_gpui::model::svg_worker::Outcome::TimedOut)
            .count(),
        1,
        "one deadline spent: {timeouts:?}"
    );
}

/// A page the helper timed out on stays with the reader when the file is
/// rewritten: the reload does not spend another deadline. Selecting it
/// afresh tries the helper again.
#[gpui_kit::test]
fn a_reload_of_a_timed_out_page_goes_straight_to_the_reader(cx: &mut TestAppContext) {
    use explorer_gpui::model::svg_worker::Outcome;
    let fx = page_fixture_with(cx, 1200., Duration::from_millis(800));
    let timeouts = |cx: &mut TestAppContext| {
        cx.read(|cx| AppState::get(cx).svg.outcomes())
            .iter()
            .filter(|o| **o == Outcome::TimedOut)
            .count()
    };
    show_preview(cx, &fx);
    settle(cx, &fx);
    // Deadlines are wall-clock, and the page shown first is an ordinary
    // one that a starved machine can time out too: count only the hang
    // page's, from here.
    let before = timeouts(cx);
    select(cx, &fx, "ha");
    assert_eq!(
        preview(cx, &fx, |p| p.html_page()).engine,
        HtmlEngine::Reader
    );
    assert_eq!(timeouts(cx), before + 1);
    fs::write(
        fx.root.join("hang.html"),
        "<!doctype html><p>Hung page, rewritten</p><!--te-fault:hang-->",
    )
    .unwrap();
    fx.watcher.changed(&fx.root);
    lapse(cx, &fx);
    assert!(texts(cx, &fx).contains("Hung page, rewritten"));
    assert_eq!(
        preview(cx, &fx, |p| p.html_page()).engine,
        HtmlEngine::Reader
    );
    assert_eq!(timeouts(cx), before + 1, "no second deadline");
    select(cx, &fx, "pa");
    let away = timeouts(cx);
    select(cx, &fx, "ha");
    assert_eq!(
        timeouts(cx),
        away + 1,
        "selected afresh, the helper tries again"
    );
}

/// Two quick zooms (or resize frames) keep the page drawn: the paint
/// before them stays under the new one until that lands, even when the
/// zoom between had drawn nothing yet.
#[gpui_kit::test]
fn quick_zooms_never_blank_the_page(cx: &mut TestAppContext) {
    let fx = page_fixture(cx, 1200.);
    show_preview(cx, &fx);
    select(cx, &fx, "ta");
    assert_eq!(preview(cx, &fx, |p| p.html_page()).engine, HtmlEngine::Page);
    let held = |cx: &mut TestAppContext| preview(cx, &fx, |p| p.html_tile_images().len());
    for id in ["html-zoom-in", "html-zoom-in", "html-zoom-out", "html-fit"] {
        with_window(cx, &fx, |w, cx| w.click(id, cx));
        frames(cx, &fx, 1);
        assert!(held(cx) > 0, "{id}: drawn at once");
    }
    for frame in 0..2000 {
        frames(cx, &fx, 1);
        assert!(held(cx) > 0, "frame {frame} draws no tiles");
        if preview(cx, &fx, |p| p.html_idle()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    settle(cx, &fx);
    assert!(held(cx) > 0);
}

/// A zoom burst while the helper draws keeps the running job (no restart,
/// `a_zoom_does_not_restart_a_pending_page`) and costs at most one more
/// for the latest zoom; the running job's tiles, when they land, go under
/// the latest paint as the sharpest that covers it rather than being
/// thrown away (PV-a2 review round 3).
#[gpui_kit::test]
fn a_zoom_burst_reuses_the_running_job(cx: &mut TestAppContext) {
    let fx = page_fixture(cx, 1200.);
    let lines: String = (0..300).map(|i| format!("<p>Line {i}</p>")).collect();
    fs::write(
        fx.root.join("zoomburst.html"),
        format!("<!doctype html><!--te-fault:slow:600--><html><body>{lines}</body></html>"),
    )
    .unwrap();
    fx.watcher.changed(&fx.root);
    settle(cx, &fx);
    show_preview(cx, &fx);
    select(cx, &fx, "z");
    settle(cx, &fx);
    assert_eq!(preview(cx, &fx, |p| p.html_page()).engine, HtmlEngine::Page);
    let jobs = |cx: &mut TestAppContext| cx.read(|cx| AppState::get(cx).svg.outcomes().len());
    let before = jobs(cx);
    with_window(cx, &fx, |w, cx| w.click("html-zoom-in", cx));
    frames(cx, &fx, 2);
    let first = preview(cx, &fx, |p| p.html_page()).paint;
    assert!(
        !preview(cx, &fx, |p| p.html_idle()),
        "the first zoom is drawing"
    );
    for _ in 0..3 {
        with_window(cx, &fx, |w, cx| w.click("html-zoom-in", cx));
        frames(cx, &fx, 2);
    }
    let mut underlay = false;
    for _ in 0..2000 {
        frames(cx, &fx, 1);
        underlay |= preview(cx, &fx, |p| p.html_page()).stale_paint == first;
        if preview(cx, &fx, |p| p.html_idle()) && jobs(cx) > before + 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    settle(cx, &fx);
    let ran = jobs(cx) - before;
    assert!(ran <= 3, "{ran} helper jobs for one burst");
    assert!(
        underlay,
        "the running job's tiles went under the latest zoom"
    );
}

/// Without a helper (or when it fails), the reader shows the text.
#[gpui_kit::test]
fn without_the_helper_the_reader_shows_the_text(cx: &mut TestAppContext) {
    let fx = fixture(cx, 1200.);
    show_preview(cx, &fx);
    select(cx, &fx, "page.h");
    assert_eq!(
        preview(cx, &fx, |p| p.html_page()).engine,
        HtmlEngine::Reader
    );
    assert!(texts(cx, &fx).contains("Project overview"));
}

/// A page the helper hangs on is killed at the deadline and falls back to
/// the reader's text.
#[gpui_kit::test]
fn a_hung_page_falls_back_to_the_reader(cx: &mut TestAppContext) {
    let fx = page_fixture_with(cx, 1200., Duration::from_millis(800));
    show_preview(cx, &fx);
    select(cx, &fx, "ha");
    assert_eq!(
        preview(cx, &fx, |p| p.html_page()).engine,
        HtmlEngine::Reader
    );
    assert!(texts(cx, &fx).contains("Hung page"));
    assert!(cx.read(|cx| AppState::get(cx).svg.child().is_none()));
}

/// Shows `name` at Fit, settled.
fn open_page(cx: &mut TestAppContext, fx: &Fixture, name: &str) {
    show_preview(cx, fx);
    select(cx, fx, name);
}

/// The window position of the page's CSS point `(x, y)` at Fit.
fn page_point(cx: &mut TestAppContext, fx: &Fixture, x: f32, y: f32) -> Point<Pixels> {
    let sheet = bounds(cx, fx, "html-page");
    // The page is laid out 1280 CSS pixels wide at Fit.
    let k = f32::from(sheet.size.width) / 1280.;
    sheet.origin + point(px(x * k), px(y * k))
}

/// LB:html-preview-r3: a link of the page opens in the default handler as
/// the PDF viewer's links do; script, relative and other non-web links do
/// nothing.
#[gpui_kit::test]
fn clicking_a_link_opens_it_in_the_default_handler(cx: &mut TestAppContext) {
    let fx = page_fixture(cx, 1200.);
    open_page(cx, &fx, "links.h");
    let urls = preview(cx, &fx, |p| p.html_link_urls());
    assert_eq!(
        urls,
        [
            "https://example.test/web",
            "javascript:alert(1)",
            "docs/other.html",
            "mailto:a@example.test"
        ]
    );
    for i in [1, 2, 3, 0] {
        with_window(cx, &fx, |w, cx| w.click(("html-link", i * 32usize), cx));
        settle(cx, &fx);
    }
    assert_eq!(
        *fx.opened.lock().unwrap(),
        ["mailto:a@example.test", "https://example.test/web"],
        "only web and mail links open"
    );
}

/// Text all over, the page keeps its press: a drag from it to where the
/// preview could dock moves nothing (#2473).
#[gpui_kit::test]
fn a_drag_from_the_page_does_not_move_the_preview(cx: &mut TestAppContext) {
    let fx = page_fixture(cx, 1200.);
    open_page(cx, &fx, "text.h");
    let docked = |cx: &mut TestAppContext| {
        cx.update(|cx| AppState::get(cx).settings.preview_pane_position.clone())
    };
    let before = docked(cx);
    let files = cx
        .update_window(fx.handle, |_, w, _| w.find("pane-column").bounds())
        .unwrap();
    let to = gpui_kit::point(files.center().x, files.bottom() - px(30.));
    let from = page_point(cx, &fx, 104., 10.);
    common::drag(cx, fx.handle, from, to);
    settle(cx, &fx);
    assert_eq!(docked(cx), before);
}

/// LB:html-preview-r3: dragging across the page's text selects it (the
/// tiles draw the highlight) and Copy puts it on the clipboard; a click
/// elsewhere clears the selection.
#[gpui_kit::test]
fn dragging_over_text_selects_it_and_copy_takes_it(cx: &mut TestAppContext) {
    let fx = page_fixture(cx, 1200.);
    open_page(cx, &fx, "text.h");
    assert_eq!(preview(cx, &fx, |p| p.html_selected_text()), None);
    let before = preview(cx, &fx, |p| p.html_pixel(150., 10.));

    // From the first line's start to about ten letters into the second,
    // far short of its end in any sans-serif face.
    let (from, to) = (
        page_point(cx, &fx, 104., 10.),
        page_point(cx, &fx, 210., 34.),
    );
    common::drag(cx, fx.handle, from, to);
    settle(cx, &fx);
    let text = preview(cx, &fx, |p| p.html_selected_text()).expect("a selection");
    assert!(
        text.starts_with("Alpha beta gamma delta")
            && text.contains("Second")
            && !text.contains("runs"),
        "{text:?}"
    );
    assert_ne!(
        preview(cx, &fx, |p| p.html_pixel(150., 10.)),
        before,
        "the highlight is drawn under the selected text"
    );
    keys(cx, &fx, &common::field_chord("ctrl-c"));
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()),
        Some(text),
        "Copy takes the selected text"
    );
    // A click clears it.
    let at = page_point(cx, &fx, 400., 100.);
    common::drag(cx, fx.handle, at, at);
    settle(cx, &fx);
    assert_eq!(preview(cx, &fx, |p| p.html_selected_text()), None);
    assert_eq!(preview(cx, &fx, |p| p.html_pixel(150., 10.)), before);
}

/// Sends one left-button event to the window.
fn mouse(cx: &mut TestAppContext, fx: &Fixture, kind: Mouse, at: Point<Pixels>, count: usize) {
    use gpui_kit::{Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent};
    let event = match kind {
        Mouse::Down => MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: count,
            first_mouse: false,
        }
        .to_platform_input(),
        Mouse::Move => MouseMoveEvent {
            position: at,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }
        .to_platform_input(),
        Mouse::Up => MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: count,
        }
        .to_platform_input(),
    };
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(event, cx);
    })
    .unwrap();
}

#[derive(Clone, Copy)]
enum Mouse {
    Down,
    Move,
    Up,
}

/// LB:html-preview-r3: a double click selects the word under it, a triple
/// click its paragraph, and a drag after either grows by words.
#[gpui_kit::test]
fn double_and_triple_clicks_select_a_word_and_a_paragraph(cx: &mut TestAppContext) {
    let fx = page_fixture(cx, 1200.);
    open_page(cx, &fx, "text.h");
    // 172px is inside "beta" of the first line (100px in, 20px type).
    let beta = page_point(cx, &fx, 172., 10.);
    for (count, want) in [(2, "beta"), (3, "Alpha beta gamma delta")] {
        mouse(cx, &fx, Mouse::Down, beta, count);
        mouse(cx, &fx, Mouse::Up, beta, count);
        settle(cx, &fx);
        assert_eq!(
            preview(cx, &fx, |p| p.html_selected_text()).as_deref(),
            Some(want),
            "click count {count}"
        );
    }
    assert!(
        !preview(cx, &fx, |p| p.is_fullscreen()),
        "the page is a frame: its double click is not the pane's fullscreen gesture"
    );
    // A double click and a drag on into the second line keeps whole words.
    let into_second = page_point(cx, &fx, 185., 34.);
    mouse(cx, &fx, Mouse::Down, beta, 2);
    mouse(cx, &fx, Mouse::Move, into_second, 2);
    mouse(cx, &fx, Mouse::Up, into_second, 2);
    settle(cx, &fx);
    let text = preview(cx, &fx, |p| p.html_selected_text()).expect("a selection");
    assert!(
        text.starts_with("beta gamma delta") && text.ends_with("Second line"),
        "{text:?}"
    );
    // A single click clears it.
    mouse(cx, &fx, Mouse::Down, beta, 1);
    mouse(cx, &fx, Mouse::Up, beta, 1);
    settle(cx, &fx);
    assert_eq!(preview(cx, &fx, |p| p.html_selected_text()), None);
}

/// LB:html-preview-r3: holding a selection drag past the viewport's bottom
/// scrolls the page on and the selection with it, until the pointer comes
/// back or lets go.
#[gpui_kit::test]
fn dragging_a_selection_past_the_edge_scrolls_the_page(cx: &mut TestAppContext) {
    let fx = page_fixture(cx, 1200.);
    open_page(cx, &fx, "tall.h");
    let top = |cx: &mut TestAppContext| preview(cx, &fx, |p| p.html_scroll_top());
    assert_eq!(top(cx), 0.0);
    let view = bounds(cx, &fx, "html-viewport");
    let from = page_point(cx, &fx, 20., 24.);
    let below = point(from.x, view.bottom() + px(40.));
    mouse(cx, &fx, Mouse::Down, from, 1);
    mouse(cx, &fx, Mouse::Move, point(from.x, view.center().y), 1);
    mouse(cx, &fx, Mouse::Move, below, 1);
    for _ in 0..30 {
        cx.executor().advance_clock(Duration::from_millis(16));
        settle(cx, &fx);
    }
    let scrolled = top(cx);
    assert!(scrolled > 100.0, "the page scrolled on: {scrolled}");
    // Back inside the viewport it stops, and the selection holds what the
    // drag went over: lines past where the pointer's own height reaches (about line 37).
    mouse(cx, &fx, Mouse::Move, point(from.x, view.center().y), 1);
    let held = top(cx);
    for _ in 0..10 {
        cx.executor().advance_clock(Duration::from_millis(16));
        settle(cx, &fx);
    }
    assert_eq!(top(cx), held, "inside the viewport the page stays");
    let text = preview(cx, &fx, |p| p.html_selected_text()).expect("a selection");
    let last = (0..300)
        .rev()
        .find(|i| text.contains(&format!("Line {i}")))
        .unwrap();
    assert!(
        last > 50 && text.contains("Line 20"),
        "the selection reaches lines the pointer's height alone would not: {last}"
    );
    // Released past the edge, it stops too.
    mouse(cx, &fx, Mouse::Move, below, 1);
    mouse(cx, &fx, Mouse::Up, below, 1);
    let released = top(cx);
    for _ in 0..10 {
        cx.executor().advance_clock(Duration::from_millis(16));
        settle(cx, &fx);
    }
    assert_eq!(top(cx), released, "a release ends the scrolling");
}

/// Scrolls the page to `top` logical pixels down, as the wheel would.
fn preview_scroll(cx: &mut TestAppContext, fx: &Fixture, top: f32) {
    fx.ws.update(cx, |ws, cx| {
        ws.preview().update(cx, |p, cx| p.scroll_html_page(top, cx))
    });
    settle(cx, fx);
}

/// LB:html-preview-r3: a `position: fixed` header stays at the viewport's
/// top while the page scrolls, and is not in the page's own tiles (which
/// would draw it at the top of the page, scrolled away).
#[gpui_kit::test]
fn a_fixed_header_stays_at_the_viewport_top_while_the_page_scrolls(cx: &mut TestAppContext) {
    let fx = page_fixture(cx, 1200.);
    open_page(cx, &fx, "fixed.h");
    let top = |cx: &mut TestAppContext| {
        (
            bounds(cx, &fx, "html-pinned").top() - bounds(cx, &fx, "html-viewport").top(),
            preview(cx, &fx, |p| p.html_pinned_pixel(300., 20.)),
        )
    };
    let (at, header) = top(cx);
    assert_eq!(at, px(0.), "the layer sits at the viewport's top");
    assert_eq!(header, Some([255, 0, 0, 255]), "the header is drawn in it");
    assert_eq!(
        preview(cx, &fx, |p| p.html_pinned_pixel(20., 300.)).map(|p| p[3]),
        Some(0)
    );
    assert_eq!(
        preview(cx, &fx, |p| p.html_pixel(20., 20.)),
        Some([0, 255, 0, 255]),
        "the page's top is the page, not the header"
    );

    preview_scroll(cx, &fx, 1500.);
    assert!(preview(cx, &fx, |p| p.html_scroll_top()) > 1000.);
    let (at, header) = top(cx);
    assert_eq!(at, px(0.), "still at the viewport's top after scrolling");
    assert_eq!(header, Some([255, 0, 0, 255]));
    assert_eq!(
        preview(cx, &fx, |p| p.html_pixel(20., 20.)),
        Some([0, 255, 0, 255]),
        "the scrolled tiles do not hold the header at the page top"
    );
    // The link in the header is in the layer too, and works from it.
    with_window(cx, &fx, |w, cx| w.click(("html-pinned-link", 0usize), cx));
    settle(cx, &fx);
    assert_eq!(*fx.opened.lock().unwrap(), ["https://example.test/menu"]);
}

/// LB:html-preview-r3: a `#section` link scrolls the page so its target is
/// at the viewport's top; `#top` goes back.
#[gpui_kit::test]
fn a_fragment_link_scrolls_to_its_target(cx: &mut TestAppContext) {
    let fx = page_fixture(cx, 1200.);
    open_page(cx, &fx, "anchors.h");
    assert_eq!(preview(cx, &fx, |p| p.html_scroll_top()), 0.);
    with_window(cx, &fx, |w, cx| w.click(("html-link", 0usize), cx));
    settle(cx, &fx);
    let at = preview(cx, &fx, |p| p.html_scroll_top());
    assert!(
        (at - 700.).abs() < 1.5,
        "the heading's top is 700px down: {at}"
    );
    assert!(fx.opened.lock().unwrap().is_empty(), "nothing is opened");
    preview_scroll(cx, &fx, 100_000.);
    with_window(cx, &fx, |w, cx| w.click(("html-link", 32usize), cx));
    settle(cx, &fx);
    assert_eq!(preview(cx, &fx, |p| p.html_scroll_top()), 0.);
}

//! Headless tests for the HTML preview (`e2e/html-preview.spec.ts`, #1332,
//! #1352, #1361): HTML files in a temp dir, driven with simulated input.
//! Each test asserts what the preview shows: the document's text, the zoom
//! label, how wide the page is painted and where the viewport scrolls.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use explorer_gpui::domain::html_zoom::Zoom;
use explorer_gpui::model::preview::{Loader, PreviewContent, PreviewSubject};
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::app_state::AppState;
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

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    watcher: ManualWatcher,
}

fn fixture(cx: &mut TestAppContext, width: f32) -> Fixture {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::write(root.join("page.html"), document_source()).unwrap();
    fs::write(root.join("page.HTM"), document_source()).unwrap();
    fs::write(root.join("source.txt"), "<h1>Keep this as source</h1>").unwrap();
    fs::write(root.join("wide.html"), wide_source()).unwrap();
    fs::write(root.join("slow.html"), "<h1>Obsolete preview</h1>").unwrap();
    let lines: String = (0..300).map(|i| format!("<p>Line {i}</p>")).collect();
    fs::write(
        root.join("tall.html"),
        format!("<!doctype html><html><body>{lines}</body></html>"),
    )
    .unwrap();
    let start = explorer_gpui::domain::wire::to_wire(&root);
    let watcher = ManualWatcher::default();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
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
    };
    settle(cx, &fx);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
            .unwrap();
    }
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

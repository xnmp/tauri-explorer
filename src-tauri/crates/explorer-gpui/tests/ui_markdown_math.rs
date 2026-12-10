//! Headless tests for math in the Markdown preview (`e2e/markdown-math.spec.ts`,
//! and #1418's `e2e/markdown-preview-navigation.spec.ts`): Markdown files in
//! a temp dir, their formulas typeset by the shell's own binary as the
//! out-of-process helper. Each test asserts what the preview shows: which
//! formulas are drawn (with ink), which stay text, where a block sits, and
//! which files the helper was asked to typeset.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::model::svg_raster::{Helper, FAULTS_ENV};
use explorer_gpui::model::svg_worker::SvgWorker;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::preview::math::{Shown, State};
use explorer_gpui::ui::preview::PreviewView;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::InputEvent as _;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext,
    WindowBounds, WindowOptions,
};
use tempfile::TempDir;

/// `e2e/markdown-math.spec.ts`'s fixture (`mock-invoke.ts`, math.md).
const SPEC: &str = "# Math\n\nInline Euler: $e^{i\\pi} + 1 = 0$ and also \\(a^2 + b^2 = c^2\\).\n\nPrices stay text: it costs $5 and $10 in total.\n\n$$\n\\int_0^1 x^2 \\, dx = \\frac{1}{3}\n$$\n\nCode stays literal: `$x^2$`\n\n```\n$$ not math $$\n```\n";

struct Fixture {
    _dir: TempDir,
    /// The helper's fault scratch folder: `te-fault:count:<name>` in a
    /// formula counts the children started for it there.
    scratch: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    /// The root's wire path.
    start: String,
}

/// root/{a-first.txt, files…}.
fn fixture(cx: &mut TestAppContext, files: &[(String, String)]) -> Fixture {
    fixture_with(cx, files, |_| {})
}

fn fixture_with(
    cx: &mut TestAppContext,
    files: &[(String, String)],
    configure: impl FnOnce(&mut AppState),
) -> Fixture {
    fixture_deadline(
        cx,
        files,
        explorer_gpui::model::svg_worker::DEADLINE,
        configure,
    )
}

/// [`fixture_with`], the helper's children killed past `deadline`.
fn fixture_deadline(
    cx: &mut TestAppContext,
    files: &[(String, String)],
    deadline: Duration,
    configure: impl FnOnce(&mut AppState),
) -> Fixture {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::write(root.join("a-first.txt"), "first").unwrap();
    for (name, text) in files {
        fs::write(root.join(name), text).unwrap();
    }
    let scratch = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))
        .unwrap()
        .keep();
    let helper =
        Helper::at(env!("CARGO_BIN_EXE_explorer-gpui")).with_env(FAULTS_ENV, scratch.clone());
    let start = explorer_gpui::domain::wire::to_wire(&root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        state.svg = Arc::new(SvgWorker::with_deadline(Some(helper), deadline));
        configure(&mut state);
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        workspace_window(start.clone(), cx)
    });
    let fx = Fixture {
        _dir: dir,
        scratch,
        handle,
        ws,
        start,
    };
    settle(cx, &fx);
    fx
}

fn workspace_window(
    start: String,
    cx: &mut gpui_kit::App,
) -> (AnyWindowHandle, Entity<WorkspaceView>) {
    let opts = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Point::default(),
            size: size(px(1200.), px(800.)),
        })),
        ..Default::default()
    };
    let (handle, ws) = gpui_kit::open_window(opts, cx, move |w, cx| {
        cx.new(|cx| WorkspaceView::new(start, w, cx))
    })
    .expect("window");
    (handle, ws)
}

fn frame(cx: &mut TestAppContext, fx: &Fixture) {
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
}

/// Runs the scheduler and draws until the preview has loaded and typeset
/// everything (formulas are typeset by a child process, in real time; up
/// to 20 s).
fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    for _ in 0..2000 {
        for _ in 0..3 {
            cx.run_until_parked();
            frame(cx, fx);
        }
        let busy = preview(cx, fx, |p, _| p.is_loading() || !p.math_idle())
            || !cx.read(|cx| AppState::get(cx).svg.is_idle());
        if !busy {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the preview never settled");
}

fn preview<R>(
    cx: &mut TestAppContext,
    fx: &Fixture,
    f: impl FnOnce(&PreviewView, &gpui_kit::App) -> R,
) -> R {
    fx.ws.read_with(cx, |ws, cx| f(ws.preview().read(cx), cx))
}

fn math(cx: &mut TestAppContext, fx: &Fixture) -> Vec<Shown> {
    preview(cx, fx, |p, cx| p.math(cx))
}

fn with_window<R>(
    cx: &mut TestAppContext,
    fx: &Fixture,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    cx.update_window(fx.handle, |_, w, cx| f(w, cx)).unwrap()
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

/// Selects the file starting with `prefix` and shows the preview.
fn open(cx: &mut TestAppContext, fx: &Fixture, prefix: &str) {
    select(cx, fx, prefix);
    keys(cx, fx, "space");
    settle(cx, fx);
}

/// The visible text the window drew.
fn texts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible())
            .map(|t| t.text().to_string())
            .collect()
    })
}

/// How many helper children were started with `te-fault:count:<name>`.
fn started(fx: &Fixture, name: &str) -> usize {
    fs::read(fx.scratch.join(format!("count-{name}")))
        .map(|b| b.len())
        .unwrap_or(0)
}

fn drawn(shown: &Shown) -> bool {
    matches!(shown.state, State::Drawn { ink: true, .. })
}

#[gpui_kit::test]
fn the_spec_document_draws_three_formulas_and_leaves_prices_and_code_alone(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx, &[("math.md".into(), SPEC.into())]);
    open(cx, &fx, "m");
    let shown = math(cx, &fx);
    let summary: Vec<_> = shown
        .iter()
        .map(|s| (s.tex.as_str(), s.display, s.block))
        .collect();
    assert_eq!(
        summary,
        vec![
            ("e^{i\\pi} + 1 = 0", false, false),
            ("a^2 + b^2 = c^2", false, false),
            ("\\int_0^1 x^2 \\, dx = \\frac{1}{3}", true, true),
        ]
    );
    assert!(
        shown.iter().all(drawn),
        "every formula drawn in KaTeX's fonts: {shown:?}"
    );
    let text = texts(cx, &fx).join("\n");
    assert!(text.contains("it costs $5 and $10 in total."), "{text}");
    assert!(text.contains("$x^2$"), "inline code stays literal: {text}");
    assert!(
        text.contains("$$ not math $$"),
        "a code block stays literal: {text}"
    );
    // Inline formulas sit on the text line they belong to.
    let line = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|t| t.visible() && t.text().starts_with("Inline Euler"))
            .map(|t| t.bounds())
            .expect("the paragraph's text")
    });
    let euler = with_window(cx, &fx, |w, _| w.find(("md-math-inline", 0usize)).bounds());
    assert!(
        euler.left() >= line.right() - px(1.)
            && euler.top() < line.bottom()
            && euler.bottom() > line.top()
            && euler.size.height > px(8.),
        "{euler:?} after {line:?}"
    );
    // The display block sits in the document column, the formula centred.
    let document = with_window(cx, &fx, |w, _| w.find("preview-document").bounds());
    let block = with_window(cx, &fx, |w, _| w.find(("md-math-block", 2usize)).bounds());
    let picture = with_window(cx, &fx, |w, _| w.find(("md-math-picture", 2usize)).bounds());
    assert!(
        block.left() >= document.left() && block.right() <= document.right(),
        "{block:?} in {document:?}"
    );
    let centre = |b: Bounds<gpui_kit::Pixels>| f32::from(b.left() + b.right()) / 2.;
    assert!(
        (centre(picture) - centre(block)).abs() <= 1.,
        "centred: {picture:?} in {block:?}"
    );
}

#[gpui_kit::test]
fn a_formula_wider_than_the_pane_scrolls_inside_its_block(cx: &mut TestAppContext) {
    let wide = (0..40)
        .map(|i| format!("x_{{{i}}}"))
        .collect::<Vec<_>>()
        .join(" + ");
    let fx = fixture(
        cx,
        &[(
            "wide.md".into(),
            format!("Before\n\n$$\n{wide}\n$$\n\nAfter\n"),
        )],
    );
    open(cx, &fx, "w");
    assert!(math(cx, &fx).iter().all(drawn));
    let document = with_window(cx, &fx, |w, _| w.find("preview-document").bounds());
    let block = with_window(cx, &fx, |w, _| w.find(("md-math-block", 0usize)).bounds());
    let picture = with_window(cx, &fx, |w, _| w.find(("md-math-picture", 0usize)).bounds());
    assert!(
        block.right() <= document.right() && block.left() >= document.left(),
        "the block keeps to the column: {block:?} in {document:?}"
    );
    assert!(
        picture.size.width > block.size.width,
        "the formula overflows into the block's scroller: {picture:?} / {block:?}"
    );
    assert!(
        (picture.left() - block.left()).abs() <= px(1.),
        "an overflowing formula starts at the block's left edge: {picture:?}"
    );
    // A sideways wheel over the block scrolls the formula, not the page.
    let wheel = gpui_kit::ScrollEvent {
        position: block.center(),
        delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(-200.), px(0.))),
        modifiers: Default::default(),
        touch_phase: gpui_kit::TouchPhase::Moved,
        source: Default::default(),
    };
    let hover = gpui_kit::MouseMoveEvent {
        position: block.center(),
        pressed_button: None,
        modifiers: Default::default(),
    };
    for event in [hover.to_platform_input(), wheel.to_platform_input()] {
        cx.update_window(fx.handle, |_, w, cx| {
            w.dispatch_event(event, cx);
        })
        .unwrap();
        settle(cx, &fx);
    }
    settle(cx, &fx);
    let scrolled = with_window(cx, &fx, |w, _| w.find(("md-math-picture", 0usize)).bounds());
    assert!(
        scrolled.left() < picture.left() - px(100.),
        "{scrolled:?} after {picture:?}"
    );
    let text = texts(cx, &fx).join("\n");
    assert!(text.contains("After"), "the document goes on below: {text}");
}

#[gpui_kit::test]
fn a_formula_katex_rejects_shows_its_source(cx: &mut TestAppContext) {
    let fx = fixture(
        cx,
        &[(
            "bad.md".into(),
            "Good $x^2$ and bad $\\frac{1}{$ here.\n".into(),
        )],
    );
    open(cx, &fx, "b");
    let shown = math(cx, &fx);
    assert_eq!(shown.len(), 2);
    assert!(drawn(&shown[0]), "{shown:?}");
    assert!(
        matches!(&shown[1].state, State::Failed(message) if !message.is_empty()),
        "KaTeX's error: {shown:?}"
    );
    let text = texts(cx, &fx).join("\n");
    assert!(text.contains("\\frac{1}{"), "the source shows: {text}");
}

/// `e2e/markdown-preview-navigation.spec.ts`'s files: twelve, every other
/// one math-heavy (28 sections of four inline formulas and a display
/// matrix, within the preview's 200 lines), each formula unique to its
/// file, plus a counter of the helper children started for it.
fn navigation_files() -> Vec<(String, String)> {
    (1..=12)
        .map(|n| {
            let name = format!("nav-{n:02}.md");
            let text = if n % 2 == 0 {
                let mut text = format!("# File {n}\n\n$\\text{{te-fault:count:nav{n:02}}}$\n\n");
                for s in 0..28 {
                    text.push_str(&format!(
                        "## Section {s}\n\nInline $a_{{{n}}}^{s}$, $b_{{{s}}} + {n}$, $\\sqrt{{{n}{s}}}$ and $\\frac{{{s}}}{{{n}}}$.\n\n$$ \\begin{{pmatrix}} {n} & {s} \\\\ {s} & {n} \\end{{pmatrix}} $$\n\n"
                    ));
                }
                text
            } else {
                format!("# File {n}\n\nPlain text, no math.\n")
            };
            (name, text)
        })
        .collect()
}

#[gpui_kit::test]
fn arrowing_through_math_files_typesets_only_where_the_selection_stops(cx: &mut TestAppContext) {
    let fx = fixture(cx, &navigation_files());
    open(cx, &fx, "nav-01");
    assert_eq!(selected(cx, &fx), vec!["nav-01.md"]);
    // Key repeat: each key lands once the last file has loaded and its
    // math job has started, long before the helper can answer.
    for _ in 0..11 {
        cx.simulate_keystrokes(fx.handle, "down");
        cx.run_until_parked();
        frame(cx, &fx);
    }
    assert_eq!(selected(cx, &fx), vec!["nav-12.md"]);
    settle(cx, &fx);
    let shown = math(cx, &fx);
    assert_eq!(shown.len(), 1 + 28 * 5);
    assert_eq!(shown.iter().filter(|s| s.block).count(), 28);
    assert!(
        shown.iter().all(drawn),
        "the file the walk stopped on is fully typeset"
    );
    let cache = cx.read(|cx| AppState::get(cx).math.clone());
    for n in (2..12).step_by(2) {
        assert!(
            !cache.holds(&format!("\\frac{{0}}{{{n}}}")),
            "nav-{n:02}.md was passed over, yet typeset"
        );
    }
    assert!(cache.holds("\\frac{0}{12}"));
}

#[gpui_kit::test]
fn going_back_to_a_typeset_file_typesets_nothing(cx: &mut TestAppContext) {
    let fx = fixture(cx, &navigation_files());
    open(cx, &fx, "nav-02");
    assert!(math(cx, &fx).iter().all(drawn));
    let first = started(&fx, "nav02");
    assert_eq!(first, 1, "one helper child typeset all of nav-02.md");
    keys(cx, &fx, "down");
    assert_eq!(selected(cx, &fx), vec!["nav-03.md"]);
    keys(cx, &fx, "up");
    assert_eq!(selected(cx, &fx), vec!["nav-02.md"]);
    // The first frame of the revisit draws every formula from the cache.
    let shown = math(cx, &fx);
    assert_eq!(shown.len(), 141);
    assert!(shown.iter().all(drawn), "{shown:?}");
    let pictured = with_window(cx, &fx, |w, _| {
        (
            w.try_find(("md-math-inline", 0usize)).is_some(),
            w.try_find(("md-math-picture", 5usize)).is_some(),
        )
    });
    let pictured = pictured.0 && pictured.1;
    assert!(pictured, "the revisit draws the cached pictures");
    assert_eq!(
        started(&fx, "nav02"),
        first,
        "no helper child for a revisit"
    );
}

#[gpui_kit::test]
fn a_hung_typesetter_never_holds_the_selection_or_the_preview(cx: &mut TestAppContext) {
    let fx = fixture(
        cx,
        &[
            (
                "m-hang.md".into(),
                "Stuck: $x^2 \\text{te-fault:hang}$ here.\n".into(),
            ),
            ("n-next.md".into(), "# Next\n\nPlain.\n".into()),
        ],
    );
    select(cx, &fx, "m");
    cx.simulate_keystrokes(fx.handle, "space");
    // Load the file and start its job, but do not wait for the helper.
    for _ in 0..50 {
        cx.run_until_parked();
        frame(cx, &fx);
        if !preview(cx, &fx, |p, _| p.is_loading())
            && cx.read(|cx| AppState::get(cx).svg.child().is_some())
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let child = cx.read(|cx| AppState::get(cx).svg.child());
    assert!(child.is_some(), "the helper is typesetting");
    // The formula shows its source while the helper works.
    assert!(matches!(math(cx, &fx)[0].state, State::Pending));
    let text = texts(cx, &fx).join("\n");
    assert!(
        text.contains("Stuck:"),
        "the document shows at once: {text}"
    );
    // The keyboard moves on at once, and the next file shows.
    cx.simulate_keystrokes(fx.handle, "down");
    cx.run_until_parked();
    frame(cx, &fx);
    assert_eq!(selected(cx, &fx), vec!["n-next.md"]);
    settle(cx, &fx);
    let text = texts(cx, &fx).join("\n");
    assert!(text.contains("Next"), "{text}");
    assert_eq!(
        cx.read(|cx| AppState::get(cx).svg.child()),
        None,
        "the hung child was killed when its file was left"
    );
}

/// Holds preview loads open while `hold` is set.
#[derive(Default)]
struct HeldLoads {
    hold: std::sync::atomic::AtomicBool,
    waiting: std::sync::Mutex<Vec<futures::channel::oneshot::Sender<()>>>,
}

struct Holding(Arc<HeldLoads>);

impl explorer_gpui::model::preview::Loader for Holding {
    fn load(
        &self,
        subject: explorer_gpui::model::preview::PreviewSubject,
    ) -> futures::future::BoxFuture<'static, explorer_gpui::model::preview::PreviewContent> {
        let (tx, rx) = futures::channel::oneshot::channel();
        if self.0.hold.load(std::sync::atomic::Ordering::SeqCst) {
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

#[gpui_kit::test]
fn what_the_helper_typeset_for_a_file_already_left_is_dropped(cx: &mut TestAppContext) {
    let fx = fixture(
        cx,
        &[
            ("m-math.md".into(), "Left behind: $q^{7}$.\n".into()),
            ("n-next.md".into(), "# Next\n".into()),
        ],
    );
    let held = Arc::new(HeldLoads::default());
    let loader = Holding(held.clone());
    cx.update(|cx| cx.global_mut::<AppState>().preview_loader = Arc::new(loader));
    select(cx, &fx, "m");
    cx.simulate_keystrokes(fx.handle, "space");
    // Load the file and start its job: running, or (a fast helper) already
    // ended. Generously bounded, as a slow helper start must not skip the
    // rest of the test.
    let svg = cx.read(|cx| AppState::get(cx).svg.clone());
    let started = |svg: &SvgWorker| !svg.is_idle() || !svg.outcomes().is_empty();
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while !started(&svg) && std::time::Instant::now() < deadline {
        cx.run_until_parked();
        frame(cx, &fx);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(started(&svg), "the math job started");
    // The helper answers while the shell is busy elsewhere (nothing here
    // runs the shell's tasks, so the answer waits unread)…
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while !svg.is_idle() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(svg.is_idle(), "the helper answered");
    assert_eq!(
        svg.outcomes(),
        vec![explorer_gpui::model::svg_worker::Outcome::Drawn],
        "the helper typeset the formula"
    );
    // …and the selection has moved on (the next file still loading) by the
    // time the answer is read.
    held.hold.store(true, std::sync::atomic::Ordering::SeqCst);
    cx.simulate_keystrokes(fx.handle, "down");
    frame(cx, &fx);
    assert_eq!(selected(cx, &fx), vec!["n-next.md"]);
    let cache = cx.read(|cx| AppState::get(cx).math.clone());
    assert!(
        !cache.holds("q^{7}"),
        "a file the selection left is not typeset"
    );
    held.hold.store(false, std::sync::atomic::Ordering::SeqCst);
    for tx in held.waiting.lock().unwrap().drain(..) {
        let _ = tx.send(());
    }
    settle(cx, &fx);
    assert!(texts(cx, &fx).iter().any(|t| t == "Next"));
}

// ── Review round 1 (batch PV-a) ───────────────────────────────────────────

/// Another window on the fixture's folder, sharing its app state.
fn another_window(cx: &mut TestAppContext, fx: &Fixture) -> Fixture {
    let start = fx.start.clone();
    let (handle, ws) = cx.update(|cx| workspace_window(start.clone(), cx));
    Fixture {
        _dir: tempfile::tempdir().unwrap(),
        scratch: fx.scratch.clone(),
        handle,
        ws,
        start,
    }
}

/// [`settle`] over several windows, drawing each every turn.
fn settle_all(cx: &mut TestAppContext, windows: &[&Fixture]) {
    for _ in 0..2000 {
        for _ in 0..3 {
            cx.run_until_parked();
            for fx in windows {
                frame(cx, fx);
            }
        }
        let mut busy = !cx.read(|cx| AppState::get(cx).svg.is_idle());
        for fx in windows {
            busy |= preview(cx, fx, |p, _| p.is_loading() || !p.math_idle());
        }
        if !busy {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the windows never settled");
}

/// `n` formulas, each counting its helper children under `name`.
fn counted(name: &str, n: usize) -> String {
    (0..n)
        .map(|i| format!("Formula {i}: $x_{i} \\text{{te-fault:count:{name}}}$.\n\n"))
        .collect()
}

/// A shared cache smaller than the document: what the preview has been
/// given stays drawn (its working set), so nothing is asked for again
/// (the review's repro asked 469 times in 8 s).
#[gpui_kit::test]
fn a_cache_smaller_than_the_document_settles(cx: &mut TestAppContext) {
    use explorer_gpui::ui::preview::math::MathCache;
    let fx = fixture_with(cx, &[("m.md".into(), counted("small", 3))], |s| {
        s.math = Arc::new(MathCache::new(2, 1 << 30));
    });
    open(cx, &fx, "m");
    let shown = math(cx, &fx);
    assert_eq!(shown.len(), 3);
    assert!(shown.iter().all(drawn), "{shown:?}");
    let starts = started(&fx, "small");
    assert!((1..=3).contains(&starts), "{starts} helper children");
    for _ in 0..10 {
        frame(cx, &fx);
    }
    lapse(cx, &fx);
    assert_eq!(started(&fx, "small"), starts, "nothing asked again");
    assert!(math(cx, &fx).iter().all(drawn));
}

/// Two windows whose documents together pass the shared cache's bound
/// both settle, every formula drawn in each.
#[gpui_kit::test]
fn two_windows_over_the_cache_bound_both_settle(cx: &mut TestAppContext) {
    use explorer_gpui::ui::preview::math::MathCache;
    let fx = fixture_with(
        cx,
        &[
            ("m-one.md".into(), counted("one", 3)),
            ("n-two.md".into(), counted("two", 3)),
        ],
        |s| s.math = Arc::new(MathCache::new(4, 1 << 30)),
    );
    open(cx, &fx, "m");
    let other = another_window(cx, &fx);
    settle_all(cx, &[&fx, &other]);
    open(cx, &other, "n");
    settle_all(cx, &[&fx, &other]);
    for _ in 0..10 {
        frame(cx, &fx);
        frame(cx, &other);
    }
    settle_all(cx, &[&fx, &other]);
    for (window, name) in [(&fx, "one"), (&other, "two")] {
        let shown = math(cx, window);
        assert_eq!(shown.len(), 3, "{name}");
        assert!(shown.iter().all(drawn), "{name}: {shown:?}");
        assert!(
            started(window, name) <= 3,
            "{name}: {}",
            started(window, name)
        );
    }
}

/// A document whose pictures pass its working-set bound draws what fits;
/// the rest show their source with a note, asked for once, never again.
#[gpui_kit::test]
fn a_document_past_its_working_set_shows_the_rest_as_source(cx: &mut TestAppContext) {
    use explorer_gpui::ui::preview::math::MathCache;
    let document: String = (0..6)
        .map(|i| {
            format!("Square {i}: $\\rule{{3em}}{{3em}}\\,{i} \\text{{te-fault:count:big}}$.\n\n")
        })
        .collect();
    // What one formula weighs here, from a preview with room for all.
    let weight = {
        let fx = fixture(cx, &[("m.md".into(), document.clone())]);
        open(cx, &fx, "m");
        let scale = with_window(cx, &fx, |w, _| w.scale_factor());
        let shown = math(cx, &fx);
        assert!(shown.iter().all(drawn), "{shown:?}");
        shown
            .iter()
            .map(|s| match s.state {
                State::Drawn { width, height, .. } => {
                    (width * scale).round() * (height * scale).round() * 4.0
                }
                _ => 0.0,
            })
            .fold(0.0f32, f32::max) as u64
    };
    let fx = fixture_with(cx, &[("m.md".into(), document)], |s| {
        s.math = Arc::new(MathCache::new(4096, 1 << 30).with_document_budget(weight * 5 / 2));
    });
    open(cx, &fx, "m");
    let shown = math(cx, &fx);
    let fits = shown.iter().filter(|s| drawn(s)).count();
    let too_large = shown.iter().filter(|s| s.state == State::TooLarge).count();
    assert_eq!((fits, too_large), (2, 4), "{shown:?}");
    let text = texts(cx, &fx).join("\n");
    assert!(text.contains("too large to display"), "{text}");
    let starts = started(&fx, "big");
    for _ in 0..10 {
        frame(cx, &fx);
    }
    lapse(cx, &fx);
    assert_eq!(started(&fx, "big"), starts, "nothing asked again");
}

/// A formula that crashes the helper fails alone: the batch is retried in
/// halves, as the WebView typesets each formula by itself.
#[gpui_kit::test]
fn one_formula_that_crashes_the_helper_fails_alone(cx: &mut TestAppContext) {
    let fx = fixture(
        cx,
        &[(
            "m.md".into(),
            "Good $x^2$ and $y^3$ and bad $z \\text{te-fault:panic}$.\n".into(),
        )],
    );
    open(cx, &fx, "m");
    let shown = math(cx, &fx);
    assert_eq!(shown.len(), 3);
    assert!(drawn(&shown[0]) && drawn(&shown[1]), "{shown:?}");
    assert!(matches!(shown[2].state, State::Failed(_)), "{shown:?}");
}

/// PV-a-R3: hung formulas cost the Document lane a bounded number of
/// deadlines. After the batch times out each formula is sent alone (no
/// bisection: two hung formulas of eight cost five deadlines bisected),
/// so the formulas that do typeset still draw and only the hung ones fail.
#[gpui_kit::test]
fn hung_formulas_cost_one_deadline_each_not_a_bisection(cx: &mut TestAppContext) {
    use explorer_gpui::model::svg_worker::Outcome;
    let mut document = counted("hung", 6);
    for i in 6..8 {
        document.push_str(&format!(
            "Formula {i}: $y_{i} \\text{{te-fault:count:hung}}\\text{{te-fault:hang}}$.\n\n"
        ));
    }
    let fx = fixture_deadline(
        cx,
        &[("m.md".into(), document)],
        Duration::from_millis(800),
        |_| {},
    );
    open(cx, &fx, "m");
    let shown = math(cx, &fx);
    assert_eq!(shown.len(), 8);
    assert!(shown[..6].iter().all(drawn), "{shown:?}");
    assert!(
        shown[6..]
            .iter()
            .all(|s| matches!(s.state, State::Failed(_))),
        "{shown:?}"
    );
    let timeouts = cx.read(|cx| {
        AppState::get(cx)
            .svg
            .outcomes()
            .iter()
            .filter(|o| **o == Outcome::TimedOut)
            .count()
    });
    assert_eq!(timeouts, 3, "the batch, then each hung formula once");
    assert_eq!(started(&fx, "hung"), 9, "one batch, then eight alone");
}

/// PV-a-R2: the pictures a math document held that the shared cache does
/// not (here it keeps one formula) leave GPUI's atlas as soon as another,
/// non-math file shows, and when the preview itself is released.
#[gpui_kit::test]
fn a_math_documents_pictures_leave_the_atlas_when_it_goes(cx: &mut TestAppContext) {
    use explorer_gpui::ui::preview::math::MathCache;
    let cache = Arc::new(MathCache::new(1, 1 << 30));
    let fx = fixture_with(
        cx,
        &[
            ("m-math.md".into(), counted("left", 3)),
            ("n-next.txt".into(), "plain".into()),
            ("o-more.md".into(), counted("released", 3)),
        ],
        {
            let cache = cache.clone();
            move |s| s.math = cache
        },
    );
    open(cx, &fx, "m");
    assert!(math(cx, &fx).iter().all(drawn));
    assert_eq!(cache.dropped_count(), 0);
    keys(cx, &fx, "down");
    settle(cx, &fx);
    assert_eq!(selected(cx, &fx), vec!["n-next.txt"]);
    assert_eq!(cache.retired_count(), 0, "nothing waits for a math file");
    let left = cache.dropped_count();
    assert!(
        left >= 2,
        "the two uncached pictures left the atlas: {left}"
    );
    keys(cx, &fx, "down");
    settle(cx, &fx);
    assert!(math(cx, &fx).iter().all(drawn));
    let Fixture { ws, handle, .. } = fx;
    drop(ws);
    cx.update_window(handle, |_, w, _| w.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cache.retired_count(), 0);
    assert!(
        cache.dropped_count() >= left + 2,
        "a released preview's pictures left the atlas: {}",
        cache.dropped_count()
    );
}

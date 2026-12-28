//! Headless UI tests for the commit graph (`git.showGraph`) against REAL
//! temp repositories driven with the git CLI. Assertions read what the
//! window painted (rows, ref chips, detail files, modal titles) and what git
//! reports afterwards (refs, HEAD, files).

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::model::git_graph_ops::GraphOp;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::git_graph::GitGraphView;
use explorer_gpui::ui::pane::{PaneEvent, ToastKind};
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Point, SharedString,
    TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

const T0: i64 = 1_700_000_000;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    watcher: ManualWatcher,
}

/// The fixture's commits: `init` (tag v1) ← `second` (main) and
/// `init` ← `feature work` (feature).
struct Oids {
    init: String,
    second: String,
    feature: String,
}

fn s(p: &Path) -> String {
    common::wire(p)
}

fn git_env(dir: &Path, args: &[&str], time: Option<i64>) -> String {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
        .args(["-c", "core.autocrlf=false", "-c", "init.defaultBranch=main"])
        .args(args);
    if let Some(t) = time {
        let date = format!("@{t} +0000");
        cmd.env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date);
    }
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn git(dir: &Path, args: &[&str]) -> String {
    git_env(dir, args, None)
}

fn rev(dir: &Path, name: &str) -> String {
    git(dir, &["rev-parse", name]).trim().to_string()
}

fn commit(dir: &Path, file: &str, body: &str, msg: &str, time: i64) -> String {
    fs::write(dir.join(file), body).unwrap();
    git(dir, &["add", "-A"]);
    git_env(dir, &["commit", "-q", "-m", msg], Some(time));
    rev(dir, "HEAD")
}

fn repo() -> (TempDir, PathBuf, Oids) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path())
        .unwrap()
        .join("work");
    fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["config", "user.name", "t"]);
    git(&root, &["config", "user.email", "t@t"]);
    let init = commit(&root, "a.txt", "a\n", "init", T0);
    git(&root, &["tag", "v1"]);
    git(&root, &["branch", "feature"]);
    let second = commit(&root, "b.txt", "b\n", "second", T0 + 100);
    git(&root, &["switch", "-q", "feature"]);
    let feature = commit(&root, "f.txt", "f\n", "feature work", T0 + 200);
    git(&root, &["switch", "-q", "main"]);
    (
        dir,
        root,
        Oids {
            init,
            second,
            feature,
        },
    )
}

fn open(cx: &mut TestAppContext, dir: TempDir, root: PathBuf) -> Fixture {
    let start = s(&root);
    let watcher = ManualWatcher::default();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.settings.new_tab_home = false;
        // Deterministic: blocking work runs on the test scheduler.
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        // The graph is behind its feature flag (default off, as in the WebView).
        state.settings.enable_git_graph = true;
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1400.), px(900.)),
        };
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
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

fn fixture(cx: &mut TestAppContext) -> (Fixture, Oids) {
    let (dir, root, oids) = repo();
    (open(cx, dir, root), oids)
}

/// A fixture with the graph already shown.
fn shown(cx: &mut TestAppContext) -> (Fixture, Oids) {
    let (fx, oids) = fixture(cx);
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(exists(cx, &fx, "git-graph"), "graph shown");
    past_read_ahead(cx, &fx);
    (fx, oids)
}

/// Lets the pane's one read-ahead of its repository (#2291) come and go, so
/// a test that moves the clock counts only its own reads.
fn past_read_ahead(cx: &mut TestAppContext, fx: &Fixture) {
    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, fx);
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 4);
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run::keys(id));
    settle(cx, fx);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn press(cx: &mut TestAppContext, fx: &Fixture, key: &str) {
    cx.update_window(fx.handle, |_, w, cx| w.press(key, cx))
        .unwrap();
    settle(cx, fx);
}

fn type_text(cx: &mut TestAppContext, fx: &Fixture, text: &str) {
    cx.update_window(fx.handle, |_, w, cx| w.input(text, cx))
        .unwrap();
    settle(cx, fx);
}

/// Scrolls the filter popover's list (the only part of the card that
/// scrolls) to `id`, as the user's wheel would.
/// Scrolls `graph-filter-list` until the row `id` shows, and returns the
/// offset of the middle of its visible part. The list takes what the card's
/// 320px leaves (`.bf-list` shrinks to nothing first), which in the test
/// font (the fork hint wraps) can be less than a row: then the row's top
/// is brought to the list's top.
fn reveal_in_filter_list(
    cx: &mut TestAppContext,
    fx: &Fixture,
    id: &str,
) -> Point<gpui_kit::Pixels> {
    let list = ElementId::from(SharedString::from("graph-filter-list"));
    let want = id.to_string();
    for _ in 0..300 {
        let (l, e) = cx
            .update_window(fx.handle, |_, w, _| {
                let l = w.try_find("graph-filter-list").expect("the list").bounds();
                (l, w.try_find(want.clone()).expect("the row").bounds())
            })
            .unwrap();
        // +1: the row starts above the list's top; -1: it ends below the
        // bottom and starts more than a step under the top.
        let dir = if e.top() < l.top() - px(0.5) {
            1.
        } else if e.bottom() > l.bottom() + px(0.5) && e.top() > l.top() + px(6.) {
            -1.
        } else {
            let (top, bottom) = (e.top().max(l.top()), e.bottom().min(l.bottom()));
            return Point::new(e.size.width / 2., top - e.top() + (bottom - top) / 2.);
        };
        cx.update_window(fx.handle, |_, w, cx| {
            w.scroll(
                list.clone(),
                gpui_kit::ScrollDelta::Pixels(Point::new(px(0.), px(6. * dir))),
                cx,
            )
        })
        .unwrap();
        settle(cx, fx);
    }
    panic!("{id} never showed in the filter list")
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: &str) {
    const LIST_ROWS: [&str; 6] = [
        "graph-filter-local",
        "graph-filter-hide-remote",
        "graph-filter-all",
        "graph-filter-author-",
        "graph-filter-branch-",
        "graph-filter-only-",
    ];
    let at = LIST_ROWS
        .iter()
        .any(|p| id.starts_with(p))
        .then(|| reveal_in_filter_list(cx, fx, id));
    let id = ElementId::from(SharedString::from(id.to_string()));
    cx.update_window(fx.handle, |_, w, cx| match at {
        Some(at) => w.click_at(id, at, cx),
        None => w.click(id, cx),
    })
    .unwrap();
    settle(cx, fx);
}

/// Moves the pointer over element `id` and settles.
fn hover_on(cx: &mut TestAppContext, fx: &Fixture, id: &str) {
    let id = ElementId::from(SharedString::from(id.to_string()));
    cx.update_window(fx.handle, |_, w, cx| w.hover(id, cx))
        .unwrap();
    settle(cx, fx);
}

fn exists(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> bool {
    let id = id.to_string();
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).is_some())
        .unwrap()
}

/// Texts painted inside the element with id `id`.
fn texts_in(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Vec<String> {
    let want = ElementId::from(SharedString::from(id.to_string()));
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

/// The names the active pane's file list holds.
fn listed(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    fx.ws.read_with(cx, |ws, cx| {
        let st = &ws.active_pane().read(cx).state;
        (0..st.len())
            .map(|i| explorer_gpui::domain::paths::basename(&st.path_at(i)).to_string())
            .collect()
    })
}

fn row(oid: &str) -> String {
    format!("graph-row-{oid}")
}

fn graph(cx: &mut TestAppContext, fx: &Fixture) -> Entity<GitGraphView> {
    fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).graph().expect("graph shown")
    })
}

/// The oids of the graph's rows, newest first.
fn row_oids(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let g = graph(cx, fx);
    g.read_with(cx, |g, _| {
        g.state().rows().iter().map(|r| r.oid.clone()).collect()
    })
}

/// Right-clicks the row of `oid` and picks menu item `index` (separators
/// count).
fn menu(cx: &mut TestAppContext, fx: &Fixture, oid: &str, index: usize) {
    let id = ElementId::from(SharedString::from(row(oid)));
    cx.update_window(fx.handle, |_, w, cx| w.right_click(id, cx))
        .unwrap();
    settle(cx, fx);
    assert!(exists(cx, fx, "popup-menu"), "menu opened");
    cx.update_window(fx.handle, |_, w, cx| {
        w.within("popup-menu").click(index, cx)
    })
    .unwrap();
    settle(cx, fx);
}

type Toasts = Rc<std::cell::RefCell<Vec<(ToastKind, String)>>>;

/// Records the toasts the active pane raises from now on.
fn record_toasts(cx: &mut TestAppContext, fx: &Fixture) -> Toasts {
    let toasts: Toasts = Rc::default();
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let sink = toasts.clone();
    cx.update(|cx| {
        cx.subscribe(&pane, move |_, ev: &PaneEvent, _| {
            if let PaneEvent::Toast(kind, msg) = ev {
                sink.borrow_mut().push((*kind, msg.clone()));
            }
        })
        .detach()
    });
    toasts
}

fn has_toast(toasts: &Toasts, kind: ToastKind, msg: &str) -> bool {
    toasts.borrow().iter().any(|(k, m)| *k == kind && m == msg)
}

fn selected(cx: &mut TestAppContext, fx: &Fixture) -> Option<String> {
    let g = graph(cx, fx);
    g.read_with(cx, |g, _| g.state().selected().map(str::to_string))
}

fn head_branch(root: &Path) -> String {
    git(root, &["symbolic-ref", "--short", "HEAD"])
        .trim()
        .to_string()
}

fn subject(root: &Path, rev: &str) -> String {
    git(root, &["log", "-1", "--format=%s", rev])
        .trim()
        .to_string()
}

fn ref_exists(root: &Path, name: &str) -> bool {
    Command::new("git")
        .current_dir(root)
        .args(["rev-parse", "--verify", "-q", name])
        .output()
        .unwrap()
        .status
        .success()
}

/// Lets the graph's repository watch fire and its debounce run.
fn repo_changed(cx: &mut TestAppContext, fx: &Fixture) {
    assert!(
        fx.watcher.changed(&fx.root) > 0,
        "the graph watches the repo"
    );
    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, fx);
}

/// Types into the open prompt and confirms it.
fn answer_prompt(cx: &mut TestAppContext, fx: &Fixture, text: &str) {
    let g = graph(cx, fx);
    let input = g.read_with(cx, |g, _| g.prompt_input().expect("prompt open"));
    cx.update_window(fx.handle, |_, w, cx| {
        input.update(cx, |i, cx| i.set_value(text, w, cx))
    })
    .unwrap();
    settle(cx, fx);
    click(cx, fx, "graph-modal-ok");
}

fn picker_labels(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    fx.ws.read_with(cx, |ws, cx| {
        ws.picker()
            .map(|p| p.read(cx).item_labels())
            .unwrap_or_default()
    })
}

fn picker_selected(cx: &mut TestAppContext, fx: &Fixture) -> Option<String> {
    fx.ws.read_with(cx, |ws, cx| {
        ws.picker().and_then(|p| p.read(cx).selected_label())
    })
}

/// The fixture commits' date cell, in the locale's order ("Nov 14, 2023"
/// or "14 Nov 2023").
fn date() -> String {
    explorer_gpui::domain::git_graph::format_graph_date_locale(
        T0,
        explorer_gpui::ui::app_state::AppState::now_ms(),
        explorer_gpui::model::git_graph::system_date_locale(),
    )
}

// Row menu indices (separators count). A row with an inactive branch head:
const M_CREATE_BRANCH: usize = 0;
const M_CREATE_TAG: usize = 1;
const M_CHECKOUT: usize = 3;
const M_CHERRY_PICK: usize = 4;
const M_REVERT: usize = 5;
const M_MERGE: usize = 7;
const M_RESET: usize = 9;
const M_RENAME: usize = 10;
const M_DELETE_FEATURE: usize = 12;
const M_COPY_HASH_FEATURE: usize = 14;
const M_COPY_SUBJECT_FEATURE: usize = 15;
// The tagged `init` row (no branch head): ─ at 10, Delete Tag at 11.
const M_DELETE_TAG_INIT: usize = 11;

// ── Showing the graph ───────────────────────────────────────────────────────

#[gpui_kit::test]
fn rows_span_the_list_so_columns_line_up_with_the_header(cx: &mut TestAppContext) {
    // Found on the release binary: rows sized to their content, so the
    // Author/Date/Commit cells followed each message instead of sitting
    // under their headers.
    let (fx, oids) = shown(cx);
    let bounds = |cx: &mut TestAppContext, id: String| {
        cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
            .unwrap()
            .expect("element painted")
    };
    let header = bounds(cx, "graph-header-message".into());
    let short = bounds(cx, row(&oids.init));
    let long = bounds(cx, row(&oids.feature));
    assert!(
        short.right() > header.right(),
        "a row reaches past the message column: row {:?}, header message {:?}",
        short,
        header
    );
    assert_eq!(
        short.size.width, long.size.width,
        "every row has the same width"
    );
}

#[gpui_kit::test]
fn the_command_shows_history_with_refs_and_toggles_back(cx: &mut TestAppContext) {
    let (fx, o) = fixture(cx);
    assert!(!exists(cx, &fx, "git-graph"));
    run(cx, &fx, CommandId::GitShowGraph);
    assert_eq!(
        row_oids(cx, &fx),
        [o.feature.clone(), o.second.clone(), o.init.clone()],
        "newest first"
    );
    // The author avatar's initial (GG3-8) sits before the date.
    assert_eq!(
        texts_in(cx, &fx, &row(&o.feature)),
        ["feature", "feature work", "T", date().as_str()]
    );
    assert_eq!(
        texts_in(cx, &fx, &row(&o.second)),
        ["main", "second", "T", date().as_str()]
    );
    assert_eq!(
        texts_in(cx, &fx, &row(&o.init)),
        ["v1", "init", "T", date().as_str()]
    );
    assert!(exists(cx, &fx, "graph-ref-branch-main"));
    assert!(exists(cx, &fx, "graph-ref-tag-v1"));
    assert!(!exists(cx, &fx, "graph-detached"), "HEAD is on a branch");
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(
        !exists(cx, &fx, "git-graph"),
        "toggled back to the file list"
    );
    assert!(exists(cx, &fx, "nav-bar"), "with its navigation bar back");
}

/// The parity report's graph findings, against `GitGraphHeader.svelte`
/// and `GitGraphCommitRow.svelte`: no "Git Graph — repo" title row and no
/// Filter text button (the branch filter is an icon in the header's lanes
/// column), one 26px header; ref chips outlined on a 15% tint rather than
/// filled; and a "···" references button on every row that has refs.
#[gpui_kit::test]
fn the_graph_header_chips_and_reference_menu_follow_the_webview(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    let all_texts = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .map(|t| t.text().to_string())
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert!(
        !exists(cx, &fx, "nav-bar"),
        "the graph takes the navigation bar's place"
    );
    assert!(
        !all_texts
            .iter()
            .any(|t| t.starts_with("Git Graph") || t.starts_with("Filter")),
        "no title row or Filter button: {all_texts:?}"
    );
    let header = cx
        .update_window(fx.handle, |_, w, _| {
            w.try_find("graph-header").map(|e| e.bounds())
        })
        .unwrap()
        .expect("header");
    assert!(
        (header.size.height - gpui_kit::px(26.)).abs() < gpui_kit::px(0.5),
        "{header:?}"
    );
    let toggle = cx
        .update_window(fx.handle, |_, w, _| {
            w.try_find("graph-filter-toggle").map(|e| e.bounds())
        })
        .unwrap()
        .expect("the branch filter icon");
    let message = cx
        .update_window(fx.handle, |_, w, _| {
            w.try_find("graph-header-message").map(|e| e.bounds())
        })
        .unwrap()
        .unwrap();
    assert!(
        toggle.right() <= message.left(),
        "in the lanes column: {toggle:?}"
    );
    // Outlined chips: the inside is the branch hue at 15%, not opaque.
    let chip = cx
        .update_window(fx.handle, |_, w, _| {
            w.try_find("graph-ref-branch-main").map(|e| e.bounds())
        })
        .unwrap()
        .expect("main chip");
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    let centre = gpui_kit::point(f32::from(chip.center().x), f32::from(chip.center().y));
    let fill = quads
        .iter()
        .rev()
        .filter_map(|q| common::paint::paint_at(q, scale, centre))
        .find_map(|p| match p {
            common::paint::Paint::Solid(c) => Some(c),
            _ => None,
        })
        .expect("a chip fill");
    assert!(fill.a > 0.1 && fill.a < 0.3, "a 15% tint: {fill:?}");
    // The references button: on the rows with refs, not on plain ones.
    assert!(
        exists(cx, &fx, &format!("graph-refs-{}", o.second)),
        "main's row"
    );
    assert!(
        exists(cx, &fx, &format!("graph-refs-{}", o.init)),
        "v1's row"
    );
    // Clicking it opens the row's menu: its references, then its commit
    // actions (the context menu's own, ending in Copy Commit Subject).
    assert!(!exists(cx, &fx, "popup-menu"));
    click(cx, &fx, &format!("graph-refs-button-{}", o.init));
    assert!(exists(cx, &fx, "popup-menu"), "the references menu opened");
}

/// PIX-4(c), `git-graph` and `git-graph-detail` of parity run
/// 2026-12-14-125409 (`GitGraphCommitRow.svelte`, `GitGraphHeader.svelte`,
/// `GitGraphView.svelte`):
/// - `.date { font-variant-numeric: tabular-nums }`: every date the same
///   width (the WebView's 120px, GPUI's proportional 113px);
/// - `.message-content { gap: 8px }`: 8px from a chip to the next chip or
///   the message (GPUI's 4px);
/// - `.col-handle::after { top: 5px; bottom: 5px }` in its containing
///   block: 16px in the 26px header for the graph handle, 6.5px in the
///   author and date labels' 16.5px line (GPUI drew 16px for all three);
/// - the selected HEAD row is the accent at 14% over the graph body
///   (`.is-head.selected`), not 8% over the window background;
/// - the close (x) is the button's own box 10px inside the card's right
///   edge: WebKitGTK drew the `<button>` without inline padding (GPUI
///   inset its glyph 6px more).
#[gpui_kit::test]
fn graph_rows_dates_ticks_and_the_detail_follow_the_webview(cx: &mut TestAppContext) {
    use common::paint::{composite_at, painted_quads};
    let (fx, o) = shown(cx);
    let find = |cx: &mut TestAppContext, id: String| {
        let id = ElementId::from(SharedString::from(id));
        cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
            .unwrap()
            .unwrap_or_else(|| panic!("rendered"))
    };
    let texts = |cx: &mut TestAppContext| {
        cx.update_window(fx.handle, |_, w, _| gpui_kit::base::test_support::texts(w))
            .unwrap()
    };
    let date = texts(cx)
        .into_iter()
        .find(|t| {
            t.path()
                .iter()
                .any(|p| p.to_string().contains(&format!("graph-date-{}", o.init)))
        })
        .expect("the date");
    assert!(
        date.font_features()
            .tag_value_list()
            .iter()
            .any(|(t, v)| t == "tnum" && *v == 1),
        "tabular figures: {:?}",
        date.font_features()
    );

    let chip = find(cx, "graph-ref-branch-main".into());
    let message = texts(cx)
        .into_iter()
        .find(|t| t.text() == "second")
        .expect("the message")
        .bounds();
    let gap = f32::from(message.left() - chip.right());
    assert!((gap - 8.).abs() <= 0.5, "chip to message {gap}px");

    let (quads, scale) = painted_quads(cx, fx.handle);
    let tick = |cx: &mut TestAppContext, id: &str| {
        let handle = find(cx, id.into());
        quads
            .iter()
            .map(|q| common::paint::f32_bounds_scaled(q.bounds, scale))
            .find(|b| {
                b.size.width <= 2.
                    && b.origin.x >= f32::from(handle.left())
                    && b.origin.x + b.size.width <= f32::from(handle.right())
                    && b.origin.y >= f32::from(handle.top()) - 0.5
            })
            .unwrap_or_else(|| panic!("{id}'s tick"))
            .size
            .height
    };
    for (id, want) in [
        ("handle-graph", 16.),
        ("handle-author", 6.5),
        ("handle-date", 6.5),
    ] {
        let got = tick(cx, id);
        assert!(
            (got - want).abs() <= 0.6,
            "{id}: a {got}px tick, WebKit's {want}"
        );
    }

    // The body under an unselected row that is not HEAD's.
    let plain = find(cx, row(&o.init));
    let at = |b: gpui_kit::Bounds<gpui_kit::Pixels>, quads: &[gpui_kit::Quad], scale: f32| {
        composite_at(
            quads,
            scale,
            gpui_kit::point(f32::from(b.right()) - 4., f32::from(b.top()) + 3.),
        )
    };
    let body = at(plain, &quads, scale);
    click(cx, &fx, &row(&o.second));
    let (quads, scale) = painted_quads(cx, fx.handle);
    let head = find(cx, row(&o.second));
    let got = at(head, &quads, scale);
    let t = cx.read(|cx| explorer_gpui::ui::theme::Tokens::get(cx).t);
    let accent = gpui_kit::Rgba::from(explorer_gpui::ui::theme::hsla(t.accent));
    let mix = |a: f32, b: f32| a * 0.14 + b * 0.86;
    for (g, w) in [
        (got.r, mix(accent.r, body.r)),
        (got.g, mix(accent.g, body.g)),
        (got.b, mix(accent.b, body.b)),
    ] {
        assert!(
            (g - w).abs() * 255. <= 1.5,
            "selected HEAD row {got:?}, want 14% accent over {body:?}"
        );
    }

    let card = find(cx, "graph-detail".into());
    let close = find(cx, "graph-detail-close".into());
    // `right: 10px` from the padding box, inside the card's 1px border.
    let inset = f32::from(card.right() - close.right());
    assert!((inset - 11.).abs() <= 0.5, "close 10px inside: {inset}");
    // One 11px caption glyph wide, without 6px of padding either side.
    assert!(close.size.width <= px(11.), "no inline padding: {close:?}");
}

#[gpui_kit::test]
fn ctrl_alt_g_toggles_the_graph(cx: &mut TestAppContext) {
    let (fx, o) = fixture(cx);
    keys(cx, &fx, "ctrl-alt-g");
    assert!(exists(cx, &fx, &row(&o.second)));
    keys(cx, &fx, "ctrl-alt-g");
    assert!(!exists(cx, &fx, "git-graph"));
}

#[gpui_kit::test]
fn outside_a_repository_it_toasts_instead(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::write(root.join("x.txt"), "x").unwrap();
    let fx = open(cx, dir, root);
    let toasts = record_toasts(cx, &fx);
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(!exists(cx, &fx, "git-graph"));
    assert!(has_toast(
        &toasts,
        ToastKind::Info,
        "Not inside a git repository"
    ));
}

/// Finding the repository reads the disk (it can sit on a stalled mount),
/// so the command returns before it and the graph appears once the lookup
/// lands (A:098).
#[gpui_kit::test]
fn showing_the_graph_finds_its_repository_off_the_ui_thread(cx: &mut TestAppContext) {
    let (fx, _) = fixture(cx);
    // Dispatch, let its effects flush, then paint without running tasks.
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_action(Box::new(Run::keys(CommandId::GitShowGraph)), cx)
    })
    .unwrap();
    let shown_at_once = cx
        .update_window(fx.handle, |_, w, cx| {
            w.render_frame(cx);
            w.try_find("git-graph").is_some()
        })
        .unwrap();
    assert!(
        !shown_at_once,
        "the command handler looked the repository up on the UI thread"
    );
    settle(cx, &fx);
    assert!(exists(cx, &fx, "git-graph"), "graph shown once found");
}

/// A second toggle while the first is still finding the repository cancels
/// it: two presses leave the list showing, as they would with a fast disk.
#[gpui_kit::test]
fn toggling_twice_while_the_repository_lookup_runs_leaves_the_list(cx: &mut TestAppContext) {
    let (fx, _) = fixture(cx);
    for _ in 0..2 {
        cx.update_window(fx.handle, |_, w, cx| {
            w.dispatch_action(Box::new(Run::keys(CommandId::GitShowGraph)), cx)
        })
        .unwrap();
    }
    settle(cx, &fx);
    assert!(!exists(cx, &fx, "git-graph"), "the second toggle cancelled");
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(
        exists(cx, &fx, "git-graph"),
        "a later toggle still shows it"
    );
}

/// Navigating while the graph shows retargets it at the new folder's
/// repository, or closes it back to the listing outside any (`34f6e2730`).
/// The other repository's graph starts afresh (#167, `a04284eb3`: the
/// WebView keys its graph view by repository): no selected commit or open
/// details carry over from the first.
#[gpui_kit::test]
fn the_open_graph_follows_the_pane_to_another_repository_or_closes(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    click(cx, &fx, &row(&o.second));
    assert_eq!(selected(cx, &fx).as_deref(), Some(o.second.as_str()));
    assert!(exists(cx, &fx, "graph-detail"));
    let (_other_dir, other, _) = repo();
    let navigate = |cx: &mut TestAppContext, to: &Path| {
        let to = s(to);
        fx.ws.update(cx, |ws, cx| ws.navigate_active(&to, cx));
        settle(cx, &fx);
    };
    navigate(cx, &other);
    assert_eq!(
        graph(cx, &fx).read_with(cx, |g, _| g.root().to_string()),
        common::slashed(&other),
        "the graph follows into the other repository"
    );
    assert_eq!(
        selected(cx, &fx),
        None,
        "no selection bleeds across repositories"
    );
    assert!(
        !exists(cx, &fx, "graph-detail"),
        "nor the old commit's details"
    );
    let plain = tempfile::tempdir().unwrap();
    fs::write(plain.path().join("loose.txt"), "x").unwrap();
    navigate(
        cx,
        &explorer_gpui::domain::wire::canonicalize(plain.path()).unwrap(),
    );
    assert!(
        fx.ws
            .read_with(cx, |ws, cx| ws.active_pane().read(cx).graph().is_none()),
        "outside a repository the graph closes"
    );
    assert_eq!(listed(cx, &fx), ["loose.txt"]);
    keys(cx, &fx, "down");
    assert_eq!(
        fx.ws.read_with(cx, |ws, cx| ws
            .active_pane()
            .read(cx)
            .state
            .selected_entries()
            .len()),
        1,
        "the list has the keyboard after the graph closed"
    );
}

#[gpui_kit::test]
fn the_graph_is_per_pane(cx: &mut TestAppContext) {
    let (fx, _) = fixture(cx);
    keys(cx, &fx, "ctrl-shift-d");
    run(cx, &fx, CommandId::GitShowGraph);
    let shown: Vec<bool> = fx.ws.read_with(cx, |ws, cx| {
        ws.workspace()
            .active_tab()
            .panes()
            .iter()
            .map(|id| ws.pane(*id).unwrap().read(cx).graph().is_some())
            .collect()
    });
    assert_eq!(shown.len(), 2);
    assert_eq!(
        shown.iter().filter(|s| **s).count(),
        1,
        "only the active pane"
    );
}

#[gpui_kit::test]
fn a_detached_head_is_flagged(cx: &mut TestAppContext) {
    let (dir, root, o) = repo();
    git(&root, &["switch", "-q", "--detach", &o.init]);
    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    let short = &o.init[..7];
    assert_eq!(
        texts_in(cx, &fx, "graph-detached"),
        [format!("DETACHED HEAD @ {short}")]
    );
    assert_eq!(
        texts_in(cx, &fx, &row(&o.init)),
        ["HEAD", "v1", "init", "T", date().as_str()],
        "the HEAD chip sits on the checked-out commit"
    );
}

#[gpui_kit::test]
fn uncommitted_changes_get_their_own_row(cx: &mut TestAppContext) {
    let (dir, root, _) = repo();
    fs::write(root.join("a.txt"), "changed\n").unwrap();
    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    assert_eq!(row_oids(cx, &fx)[0], "*");
    assert_eq!(texts_in(cx, &fx, &row("*")), ["Uncommitted Changes (1)"]);
    // Like the WebView's synthetic row (GitGraphCommitRow.svelte), it draws
    // only its label: no author ("*" placeholder), date, commit or parent cell.
    for cell in [
        "graph-author-*",
        "graph-date-*",
        "graph-oid-*",
        "graph-parent-*",
    ] {
        assert!(
            !exists(cx, &fx, cell),
            "{cell} is drawn on the uncommitted row"
        );
    }
    click(cx, &fx, &row("*"));
    assert_eq!(
        texts_in(cx, &fx, "graph-detail"),
        ["Commit", "CHANGES", "M", "M a.txt"]
    );
}

/// A long changed-file path stays on one line: the folder part truncates
/// first and the file name stays whole inside the panel (`85312a65a`).
#[gpui_kit::test]
fn a_long_changed_file_path_truncates_on_one_line_keeping_its_name(cx: &mut TestAppContext) {
    let (dir, root, _) = repo();
    // Four repeats pass Windows' 260-character path limit under the temp
    // directory, which git refuses to index.
    let repeats = if cfg!(windows) { 2 } else { 4 };
    let folder = "src/lib/components/experimental/deeply/nested/generated/".repeat(repeats);
    fs::create_dir_all(root.join(&folder)).unwrap();
    let name = "AnExtremelyLongGeneratedComponentFileName.svelte";
    let path = format!("{folder}{name}");
    let oid = commit(&root, &path, "x\n", "long path", T0 + 300);
    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    click(cx, &fx, &row(&oid));
    let bounds = |cx: &mut TestAppContext, id: String| {
        let id = ElementId::from(SharedString::from(id));
        cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
            .unwrap()
            .expect("rendered")
    };
    let panel = bounds(cx, "graph-detail".into());
    let row_box = bounds(cx, format!("graph-file-{path}"));
    let shown_name = bounds(cx, format!("graph-file-name-{path}"));
    // One 21px body line plus 2px padding (two lines would be 46px).
    assert!(row_box.size.height <= px(25.), "one line: {row_box:?}");
    assert!(
        shown_name.right() <= panel.right() && shown_name.left() >= panel.left(),
        "the name stays inside the panel: {shown_name:?} in {panel:?}"
    );
    assert!(
        shown_name.size.width > px(200.),
        "the whole name shows: {shown_name:?}"
    );
}

// ── Selection and details ───────────────────────────────────────────────────

#[gpui_kit::test]
fn selecting_a_row_lists_its_changed_files(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    assert!(!exists(cx, &fx, "graph-detail"));
    click(cx, &fx, &row(&o.second));
    assert_eq!(texts_in(cx, &fx, "graph-detail"), ["A", "A b.txt"]);
    press(cx, &fx, "down");
    assert_eq!(selected(cx, &fx).as_deref(), Some(o.init.as_str()));
    assert_eq!(texts_in(cx, &fx, "graph-detail"), ["A", "A a.txt"]);
    press(cx, &fx, "home");
    assert_eq!(selected(cx, &fx).as_deref(), Some(o.feature.as_str()));
    assert_eq!(texts_in(cx, &fx, "graph-detail"), ["A", "A f.txt"]);
    press(cx, &fx, "escape");
    assert!(
        !exists(cx, &fx, "graph-detail"),
        "Escape closes the details"
    );
}

#[gpui_kit::test]
fn ctrl_up_and_down_follow_the_selected_line(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    click(cx, &fx, &row(&o.feature));
    // The feature line's parent is `init`, past `second` on another line.
    keys(cx, &fx, "ctrl-down");
    assert_eq!(selected(cx, &fx).as_deref(), Some(o.init.as_str()));
    assert_eq!(texts_in(cx, &fx, "graph-detail"), ["A", "A a.txt"]);
    keys(cx, &fx, "ctrl-up");
    assert_ne!(selected(cx, &fx).as_deref(), Some(o.init.as_str()));
}

#[gpui_kit::test]
fn an_external_commit_refreshes_the_open_graph(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    let third = commit(&fx.root, "c.txt", "c\n", "third", T0 + 300);
    repo_changed(cx, &fx);
    assert_eq!(row_oids(cx, &fx)[0], third);
    assert_eq!(
        texts_in(cx, &fx, &row(&third)),
        ["main", "third", "T", date().as_str()]
    );
    assert_eq!(
        texts_in(cx, &fx, &row(&o.second)),
        ["second", "T", date().as_str()],
        "main's chip moved"
    );
}

// ── Row actions ─────────────────────────────────────────────────────────────

#[gpui_kit::test]
fn create_branch_and_tag_from_a_row(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    let toasts = record_toasts(cx, &fx);
    menu(cx, &fx, &o.init, M_CREATE_BRANCH);
    assert_eq!(
        texts_in(cx, &fx, "graph-modal"),
        ["New branch name", "Create branch", "Cancel"]
    );
    answer_prompt(cx, &fx, "topic");
    assert!(!exists(cx, &fx, "graph-modal"));
    assert_eq!(rev(&fx.root, "topic"), o.init);
    assert_eq!(head_branch(&fx.root), "main", "creating does not switch");
    assert!(exists(cx, &fx, "graph-ref-branch-topic"));
    assert!(has_toast(&toasts, ToastKind::Success, "Create branch done"));

    menu(cx, &fx, &o.second, M_CREATE_TAG);
    assert_eq!(
        texts_in(cx, &fx, "graph-modal"),
        ["New tag name", "Create tag", "Cancel"]
    );
    answer_prompt(cx, &fx, "v2");
    assert_eq!(rev(&fx.root, "v2^{commit}"), o.second);
    assert!(exists(cx, &fx, "graph-ref-tag-v2"));
}

#[gpui_kit::test]
fn an_invalid_branch_name_is_refused(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    let toasts = record_toasts(cx, &fx);
    menu(cx, &fx, &o.init, M_CREATE_BRANCH);
    answer_prompt(cx, &fx, "-bad");
    assert!(!ref_exists(&fx.root, "refs/heads/-bad"));
    assert!(toasts.borrow().iter().any(|(k, _)| *k == ToastKind::Error));
}

#[gpui_kit::test]
fn rename_a_branch_from_its_row(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    menu(cx, &fx, &o.feature, M_RENAME);
    assert_eq!(
        texts_in(cx, &fx, "graph-modal"),
        ["Rename branch 'feature'", "Rename", "Cancel"]
    );
    answer_prompt(cx, &fx, "renamed");
    assert!(!ref_exists(&fx.root, "refs/heads/feature"));
    assert_eq!(rev(&fx.root, "renamed"), o.feature);
}

#[gpui_kit::test]
fn checkout_switches_to_the_rows_branch(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    menu(cx, &fx, &o.feature, M_CHECKOUT);
    assert_eq!(head_branch(&fx.root), "feature");
    assert!(fx.root.join("f.txt").exists());
    // The tagged commit has no branch: a detached checkout.
    menu(cx, &fx, &o.init, M_CHECKOUT);
    assert_eq!(rev(&fx.root, "HEAD"), o.init);
    assert!(exists(cx, &fx, "graph-detached"));
    // The badge stands until HEAD is on a branch again.
    menu(cx, &fx, &o.second, M_CHECKOUT);
    assert_eq!(head_branch(&fx.root), "main");
    assert!(!exists(cx, &fx, "graph-detached"));
}

#[gpui_kit::test]
fn cherry_pick_and_revert_add_commits_to_the_current_branch(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    menu(cx, &fx, &o.feature, M_CHERRY_PICK);
    assert_eq!(rev(&fx.root, "HEAD~1"), o.second);
    assert_eq!(subject(&fx.root, "HEAD"), "feature work");
    assert!(fx.root.join("f.txt").exists());
    let picked = rev(&fx.root, "HEAD");
    assert_eq!(row_oids(cx, &fx)[0], picked, "the graph reloaded");

    menu(cx, &fx, &o.second, M_REVERT);
    assert_eq!(subject(&fx.root, "HEAD"), "Revert \"second\"");
    assert!(!fx.root.join("b.txt").exists());
}

#[gpui_kit::test]
fn merge_then_undo_restores_the_branch(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    menu(cx, &fx, &o.feature, M_MERGE);
    assert_eq!(rev(&fx.root, "HEAD^1"), o.second);
    assert_eq!(rev(&fx.root, "HEAD^2"), o.feature);
    keys(cx, &fx, "ctrl-z");
    assert!(exists(cx, &fx, "graph-undo-confirm"), "undo asks first");
    click(cx, &fx, "graph-undo-confirm");
    assert_eq!(rev(&fx.root, "main"), o.second);
    assert_eq!(head_branch(&fx.root), "main");
    assert!(!fx.root.join("f.txt").exists());
}

#[gpui_kit::test]
fn reset_asks_for_a_mode(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    menu(cx, &fx, &o.init, M_RESET);
    assert_eq!(
        texts_in(cx, &fx, "graph-modal"),
        [
            "Reset current branch to \u{201c}init\u{201d}",
            "Soft",
            "keep changes & index",
            "Mixed",
            "keep changes, reset index",
            "Hard",
            "discard all changes",
            "Cancel"
        ]
    );
    click(cx, &fx, "graph-reset-soft");
    assert_eq!(rev(&fx.root, "main"), o.init);
    assert_eq!(
        git(&fx.root, &["diff", "--cached", "--name-only"]).trim(),
        "b.txt",
        "soft keeps the change staged"
    );
    git(&fx.root, &["reset", "-q", "--hard", &o.second]);
    repo_changed(cx, &fx);
    menu(cx, &fx, &o.init, M_RESET);
    click(cx, &fx, "graph-reset-hard");
    assert_eq!(rev(&fx.root, "main"), o.init);
    assert!(!fx.root.join("b.txt").exists(), "hard discards it");
}

#[gpui_kit::test]
fn escape_and_cancel_dismiss_a_confirmation_without_acting(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    menu(cx, &fx, &o.init, M_RESET);
    press(cx, &fx, "escape");
    assert!(!exists(cx, &fx, "graph-modal"));
    menu(cx, &fx, &o.feature, M_DELETE_FEATURE);
    click(cx, &fx, "graph-modal-cancel");
    assert!(!exists(cx, &fx, "graph-modal"));
    assert_eq!(rev(&fx.root, "main"), o.second);
    assert_eq!(rev(&fx.root, "feature"), o.feature);
}

#[gpui_kit::test]
fn deleting_an_unmerged_branch_needs_force_and_can_be_undone(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    let toasts = record_toasts(cx, &fx);
    menu(cx, &fx, &o.feature, M_DELETE_FEATURE);
    assert_eq!(
        texts_in(cx, &fx, "graph-modal"),
        [
            "Delete branch 'feature'",
            "Delete",
            "refuse if unmerged",
            "Force delete",
            "even if unmerged",
            "Cancel"
        ]
    );
    click(cx, &fx, "graph-delete-branch");
    assert_eq!(rev(&fx.root, "feature"), o.feature, "unmerged: refused");
    assert!(toasts.borrow().iter().any(|(k, _)| *k == ToastKind::Error));

    menu(cx, &fx, &o.feature, M_DELETE_FEATURE);
    click(cx, &fx, "graph-force-delete-branch");
    assert!(!ref_exists(&fx.root, "refs/heads/feature"));
    assert!(!exists(cx, &fx, "graph-ref-branch-feature"));
    assert!(has_toast(
        &toasts,
        ToastKind::Success,
        "Delete branch 'feature' done"
    ));

    keys(cx, &fx, "ctrl-z");
    click(cx, &fx, "graph-undo-confirm");
    assert_eq!(rev(&fx.root, "feature"), o.feature, "restored");
    assert!(exists(cx, &fx, "graph-ref-branch-feature"));
}

#[gpui_kit::test]
fn deleting_a_tag_can_be_undone(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    menu(cx, &fx, &o.init, M_DELETE_TAG_INIT);
    assert_eq!(texts_in(cx, &fx, "graph-modal")[0], "Delete tag 'v1'?");
    click(cx, &fx, "graph-delete-tag");
    assert!(!ref_exists(&fx.root, "refs/tags/v1"));
    keys(cx, &fx, "ctrl-z");
    click(cx, &fx, "graph-undo-confirm");
    assert_eq!(rev(&fx.root, "v1^{commit}"), o.init);
}

#[gpui_kit::test]
fn undo_with_nothing_recorded_says_so(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    let toasts = record_toasts(cx, &fx);
    keys(cx, &fx, "ctrl-z");
    assert!(!exists(cx, &fx, "graph-modal"));
    assert!(has_toast(
        &toasts,
        ToastKind::Info,
        "Nothing to undo in this git graph"
    ));
}

#[gpui_kit::test]
fn undo_is_refused_when_the_branch_moved_since(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    let toasts = record_toasts(cx, &fx);
    menu(cx, &fx, &o.feature, M_DELETE_FEATURE);
    click(cx, &fx, "graph-force-delete-branch");
    // Someone recreates the branch elsewhere before the undo.
    git(&fx.root, &["branch", "feature", &o.init]);
    repo_changed(cx, &fx);
    keys(cx, &fx, "ctrl-z");
    click(cx, &fx, "graph-undo-confirm");
    assert_eq!(rev(&fx.root, "feature"), o.init, "left alone");
    assert!(toasts.borrow().iter().any(|(k, _)| *k == ToastKind::Error));
}

#[gpui_kit::test]
fn copy_hash_and_subject_write_the_clipboard(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    menu(cx, &fx, &o.feature, M_COPY_HASH_FEATURE);
    let text = cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(text.as_deref(), Some(o.feature.as_str()));
    menu(cx, &fx, &o.feature, M_COPY_SUBJECT_FEATURE);
    let text = cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(text.as_deref(), Some("feature work"));
}

#[gpui_kit::test]
fn stash_rows_apply_and_pop(cx: &mut TestAppContext) {
    let (dir, root, _) = repo();
    fs::write(root.join("a.txt"), "stashed\n").unwrap();
    git(&root, &["stash", "-q"]);
    let stash = rev(&root, "stash@{0}");
    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(exists(cx, &fx, "graph-ref-stash-stash@{0}"));
    // Apply Stash, Pop Stash, ─, Copy Commit Hash
    menu(cx, &fx, &stash, 0);
    assert_eq!(
        fs::read_to_string(fx.root.join("a.txt")).unwrap(),
        "stashed\n"
    );
    assert!(ref_exists(&fx.root, "refs/stash"), "apply keeps the stash");
    git(&fx.root, &["checkout", "--", "a.txt"]);
    repo_changed(cx, &fx);
    menu(cx, &fx, &stash, 1);
    assert_eq!(
        fs::read_to_string(fx.root.join("a.txt")).unwrap(),
        "stashed\n"
    );
    assert!(!ref_exists(&fx.root, "refs/stash"), "pop drops it");
}

// ── Remotes ─────────────────────────────────────────────────────────────────

/// `work` with an `origin` (a bare clone) that has gained a commit on main
/// and a branch `remote-x` since `work` last fetched. Returns the new oids.
fn with_origin(root: &Path) -> (String, String) {
    let parent = root.parent().unwrap();
    git(parent, &["clone", "-q", "--bare", "work", "origin.git"]);
    git(root, &["remote", "add", "origin", "../origin.git"]);
    git(root, &["fetch", "-q", "origin"]);
    git(root, &["branch", "-q", "-u", "origin/main", "main"]);
    git(parent, &["clone", "-q", "origin.git", "other"]);
    let other = parent.join("other");
    let upstream = commit(&other, "u.txt", "u\n", "upstream", T0 + 400);
    git(&other, &["push", "-q", "origin", "main"]);
    git(&other, &["switch", "-q", "-c", "remote-x"]);
    let rx = commit(&other, "r.txt", "r\n", "remote x", T0 + 500);
    git(&other, &["push", "-q", "origin", "remote-x"]);
    (upstream, rx)
}

#[gpui_kit::test]
fn f5_fetches_every_remote_then_reloads(cx: &mut TestAppContext) {
    let (dir, root, o) = repo();
    let (upstream, rx) = with_origin(&root);
    let fx = open(cx, dir, root);
    let toasts = record_toasts(cx, &fx);
    let before = rev(&fx.root, "origin/main");
    fs::write(fx.root.join("unseen.txt"), "x").unwrap();
    keys(cx, &fx, "f5");
    assert!(
        listed(cx, &fx).contains(&"unseen.txt".to_string()),
        "without the graph F5 refreshes the file list"
    );
    assert_eq!(rev(&fx.root, "origin/main"), before, "and does not fetch");
    assert!(toasts.borrow().is_empty());
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(!exists(cx, &fx, &row(&upstream)));
    keys(cx, &fx, "f5");
    assert!(has_toast(
        &toasts,
        ToastKind::Info,
        "Refreshing graph\u{2026}"
    ));
    assert!(has_toast(
        &toasts,
        ToastKind::Success,
        "Fetched from remotes"
    ));
    assert_eq!(rev(&fx.root, "origin/main"), upstream);
    assert_eq!(
        texts_in(cx, &fx, &row(&upstream)),
        ["origin/main", "upstream", "T", date().as_str()]
    );
    assert_eq!(
        texts_in(cx, &fx, &row(&rx)),
        ["origin/remote-x", "remote x", "T", date().as_str()]
    );
    assert_eq!(head_branch(&fx.root), "main", "fetch does not move HEAD");
    assert_eq!(rev(&fx.root, "main"), o.second, "fetch does not merge");
}

#[gpui_kit::test]
fn a_remote_only_branch_checks_out_as_a_tracking_branch(cx: &mut TestAppContext) {
    let (dir, root, _) = repo();
    let (_, rx) = with_origin(&root);
    git(&root, &["fetch", "-q", "origin"]);
    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    // Create Branch, Create Tag, ─, Checkout remote-x (tracking origin/remote-x)
    menu(cx, &fx, &rx, 3);
    assert_eq!(head_branch(&fx.root), "remote-x");
    assert_eq!(
        git(
            &fx.root,
            &["rev-parse", "--abbrev-ref", "remote-x@{upstream}"]
        )
        .trim(),
        "origin/remote-x"
    );
    // `.ref-remote-sub`: the remote as a pill inside the branch chip.
    assert_eq!(
        texts_in(cx, &fx, &row(&rx))[..2],
        ["remote-x", "origin"],
        "the local branch folds its remote twin"
    );
}

// ── Filters ─────────────────────────────────────────────────────────────────

/// TEXT-O2 (`GitGraphBranchFilter.svelte:304-310`): `.bf-heading` is
/// `--font-size-caption` (11px, `+page.svelte:384`) at 0.08em, in the
/// popover's `font-weight: 400` (`.branch-popover`); the shell drew 10px
/// semibold.
#[gpui_kit::test]
fn the_filter_headings_are_11px_regular(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    click(cx, &fx, "graph-filter-toggle");
    let bar = ElementId::from(SharedString::from("graph-filter-bar"));
    for zoom in [100u32, 140] {
        set_zoom(cx, &fx, zoom);
        let headings: Vec<_> = cx
            .update_window(fx.handle, |_, w, _| {
                gpui_kit::base::test_support::texts(w)
                    .into_iter()
                    .filter(|t| {
                        t.path().contains(&bar)
                            && ["FORK POINT", "COMMITS", "BRANCHES"].contains(&t.text())
                    })
                    .map(|t| (t.text().to_string(), t.font_size(), t.font_weight()))
                    .collect()
            })
            .unwrap();
        assert_eq!(headings.len(), 3, "{zoom}%: {headings:?}");
        for (text, size, weight) in headings {
            let z = zoom as f32 / 100.;
            assert!(
                (f32::from(size) - 11. * z).abs() <= 0.01,
                "{zoom}%: {text} at {size:?}, CSS 11px"
            );
            assert_eq!(weight, gpui_kit::FontWeight::NORMAL, "{zoom}%: {text}");
        }
    }
}

/// `.branch-popover` (`GitGraphBranchFilter.svelte:256-270`): a 240px card at
/// `left: 6px` under the header's branch glyph, over the graph, which stays
/// visible to its right (the shell spanned the whole graph and hid it).
#[gpui_kit::test]
fn the_filter_popover_is_a_240px_card_anchored_under_the_glyph(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    click(cx, &fx, "graph-filter-toggle");
    for zoom in [100u32, 140] {
        set_zoom(cx, &fx, zoom);
        let z = zoom as f32 / 100.;
        let graph = bounds_of(cx, &fx, "git-graph");
        let card = bounds_of(cx, &fx, "graph-filter-bar");
        let glyph = bounds_of(cx, &fx, "graph-filter-toggle");
        let (cw, cl) = (f32::from(card.size.width), f32::from(card.left()));
        assert!(
            (cw - 240. * z).abs() <= 1.,
            "{zoom}%: width {cw}, CSS 240px"
        );
        assert!(
            (cl - (f32::from(graph.left()) + 6. * z)).abs() <= 1.,
            "{zoom}%: left {cl} is 6px in from the graph"
        );
        assert!(
            card.left() <= glyph.left() + px(6. * z),
            "{zoom}%: under the glyph"
        );
        assert!(
            card.top() >= glyph.bottom() - px(1.),
            "{zoom}%: below the glyph"
        );
        assert!(
            f32::from(card.size.height) <= 320. * z + 1.,
            "{zoom}%: max-height 320px, got {:?}",
            card.size.height
        );
        // The graph stays visible beside the card: a row reaches past it.
        let rows_right = cx
            .update_window(fx.handle, |_, w, _| {
                common::layout::observed(w, "git-graph")
                    .into_iter()
                    .filter(|e| e.id().starts_with("graph-row-"))
                    .map(|e| px(e.rect.x1))
                    .fold(px(0.), |a, b| a.max(b))
            })
            .unwrap();
        assert!(
            rows_right > card.right() + px(100.),
            "{zoom}%: rows end at {rows_right:?}, past the card's {:?}",
            card.right()
        );
    }
}

/// The card's sections run FORK POINT (two full-width selects, Jump, caption),
/// COMMITS (path filter), BRANCHES (search, then the list); the selects and
/// Jump span the card's content width (`.bf-fork-controls`, 6px padding).
/// `.bf-row` (`GitGraphBranchFilter.svelte`): body text on its 1.5 line
/// with 3px 6px padding, so a toggle row is 27px, and the list that
/// overflows the 320px card shows its scrollbar, as the WebView's
/// `overflow-y: auto` does (git-lab-filter-popover, 2026-12-20: GPUI's rows
/// were 22px of 12px text with a hand-drawn box, and the list no bar).
#[gpui_kit::test]
fn the_filter_list_rows_and_scrollbar_follow_the_webview(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    click(cx, &fx, "graph-filter-toggle");
    let z = f32::from(bounds_of(cx, &fx, "graph-filter-bar").size.width) / 240.;
    for id in ["graph-filter-local", "graph-filter-hide-remote"] {
        let row = bounds_of(cx, &fx, id);
        assert!(
            (f32::from(row.size.height) - 27. * z).abs() <= 1.,
            "{id} is a 27px row: {row:?}"
        );
    }
    let strip = cx
        .update_window(fx.handle, |_, w, _| {
            w.within("graph-filter-list-vbar")
                .try_find("scrollbar-strip")
                .map(|e| e.bounds())
        })
        .unwrap();
    assert!(
        strip.is_some(),
        "the overflowing branch list shows its scrollbar"
    );
}

#[gpui_kit::test]
fn the_filter_popover_sections_and_selects_follow_the_webview(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    click(cx, &fx, "graph-filter-toggle");
    let card = bounds_of(cx, &fx, "graph-filter-bar");
    let heading_y = |cx: &mut TestAppContext, name: &str| {
        let bar = ElementId::from(SharedString::from("graph-filter-bar"));
        cx.update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|t| t.path().contains(&bar) && t.text() == name)
                .map(|t| t.bounds().top())
        })
        .unwrap()
        .unwrap_or_else(|| panic!("heading {name}"))
    };
    let (fork, commits, branches) = (
        heading_y(cx, "FORK POINT"),
        heading_y(cx, "COMMITS"),
        heading_y(cx, "BRANCHES"),
    );
    let first = bounds_of(cx, &fx, "graph-merge-first");
    let second = bounds_of(cx, &fx, "graph-merge-second");
    let jump = bounds_of(cx, &fx, "graph-merge-jump");
    let path = bounds_of(cx, &fx, "graph-path-filter");
    let search = bounds_of(cx, &fx, "graph-branch-search");
    let local = bounds_of(cx, &fx, "graph-filter-local");
    let order = [
        fork,
        first.top(),
        second.top(),
        jump.top(),
        commits,
        path.top(),
        branches,
        search.top(),
        local.top(),
    ];
    assert!(
        order.windows(2).all(|p| p[0] < p[1]),
        "section order {order:?}"
    );
    // Content width: 240 - 2 border - 12 padding, in design px.
    let want = f32::from(card.size.width) * (226. / 240.);
    for (name, b) in [("first", first), ("second", second), ("jump", jump)] {
        assert!(
            (f32::from(b.size.width) - want).abs() <= 1.5,
            "{name} spans the content width: {:?} vs {want}",
            b.size.width
        );
        assert!(
            (f32::from(b.left() - card.left()) - 7. * f32::from(card.size.width) / 240.).abs()
                <= 1.5,
            "{name} starts at the 6px padding"
        );
    }
    // Vertical rhythm: `.bf-heading` and `.bf-fork-hint` inherit the body's
    // `line-height: 1.5` (11px: 16.5), Jump is a `<button>` (13px Inter's
    // `normal` line, 5px padding, 1px border); controls gap and pad 6, a
    // heading's padding 6/2, the field's margin 6.
    let z = f32::from(card.size.width) / 240.;
    let jump_h = explorer_gpui::domain::dialog::webkit_normal_line(13., 1.) + 12.;
    let hint = bounds_of(cx, &fx, "graph-merge-hint");
    let lines = (f32::from(hint.size.height) / z / 16.5).round().max(1.);
    let pitches = [
        ("Jump's height", f32::from(jump.size.height), jump_h),
        (
            "Jump to the hint",
            f32::from(hint.top() - jump.bottom()),
            6.,
        ),
        ("the hint's line", f32::from(hint.size.height) / lines, 16.5),
        (
            "the hint to COMMITS",
            f32::from(commits - hint.bottom()),
            6. + 6.,
        ),
        (
            "COMMITS to the path field",
            f32::from(path.top() - commits),
            16.5 + 2. + 6.,
        ),
        (
            "BRANCHES to the search",
            f32::from(search.top() - branches),
            16.5 + 2. + 6.,
        ),
    ];
    for (name, got, css) in pitches {
        assert!(
            (got / z - css).abs() <= 0.75,
            "{name}: {} design px, CSS {css}",
            got / z
        );
    }
}

/// `autofocus` on `.bf-search`: opening the popover puts the caret in the
/// branch filter, so typing narrows the branch list and leaves the path
/// filter alone (the shell focused the path filter).
#[gpui_kit::test]
fn opening_the_filter_popover_focuses_the_branch_search(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    click(cx, &fx, "graph-filter-toggle");
    type_text(cx, &fx, "feat");
    assert!(exists(cx, &fx, "graph-filter-branch-feature"));
    assert!(
        !exists(cx, &fx, "graph-filter-branch-main"),
        "typed into the branch search"
    );
    let g = graph(cx, &fx);
    assert_eq!(g.read_with(cx, |g, _| g.file_filter().to_string()), "");
}

/// `.menu-backdrop` (`GitGraphBranchFilter.svelte:90-96`): a press anywhere
/// outside the card closes it and does not reach what is under it.
#[gpui_kit::test]
fn a_click_outside_the_filter_popover_closes_it(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    let before = selected(cx, &fx);
    click(cx, &fx, "graph-filter-toggle");
    assert!(exists(cx, &fx, "graph-filter-bar"));
    click(cx, &fx, &row(&o.second));
    assert!(!exists(cx, &fx, "graph-filter-bar"), "closed");
    assert_eq!(
        selected(cx, &fx),
        before,
        "the press did not select the row"
    );
}

/// The selects' first option, "First branch\u{2026}" / "Second branch\u{2026}"
/// (value ""), clears the choice; Jump needs both set and different.
#[gpui_kit::test]
fn the_empty_select_option_clears_the_choice_and_disables_jump(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    click(cx, &fx, "graph-filter-toggle");
    click(cx, &fx, "graph-merge-first");
    click(cx, &fx, "graph-merge-opt-1-refs/heads/feature");
    click(cx, &fx, "graph-merge-second");
    click(cx, &fx, "graph-merge-opt-2-refs/heads/main");
    assert_eq!(texts_in(cx, &fx, "graph-merge-first"), ["feature"]);
    click(cx, &fx, "graph-merge-first");
    click(cx, &fx, "graph-merge-opt-1-");
    assert_eq!(
        texts_in(cx, &fx, "graph-merge-first"),
        ["First branch\u{2026}"],
        "cleared"
    );
    click(cx, &fx, "graph-merge-jump");
    assert_eq!(
        texts_in(cx, &fx, "graph-header-message"),
        ["Message"],
        "Jump is disabled with a select empty"
    );
}

/// Layout invariants: the card's controls and rows sit inside it, never
/// overlapping, at each zoom.
#[gpui_kit::test]
fn the_filter_popover_lays_out_cleanly(cx: &mut TestAppContext) {
    use common::layout::{assert_clean, collect, Axis, Rect, Role};
    let (fx, _) = shown(cx);
    click(cx, &fx, "graph-filter-toggle");
    for zoom in [100u32, 140] {
        set_zoom(cx, &fx, zoom);
        let card = bounds_of(cx, &fx, "graph-filter-bar");
        let surface = cx
            .update_window(fx.handle, |_, w, _| {
                collect(
                    w,
                    "filter popover",
                    &["graph-filter-bar"],
                    Rect::of(card),
                    Axis::Y,
                    |id| match id {
                        "graph-filter-list" => Some(Role::Container),
                        "graph-merge-first"
                        | "graph-merge-second"
                        | "graph-merge-jump"
                        | "graph-path-filter"
                        | "graph-branch-search" => Some(Role::Part),
                        id if id.starts_with("graph-filter-branch-")
                            || id.starts_with("graph-filter-only-")
                            || [
                                "graph-filter-local",
                                "graph-filter-hide-remote",
                                "graph-filter-all",
                            ]
                            .contains(&id) =>
                        {
                            Some(Role::Item)
                        }
                        _ => None,
                    },
                )
            })
            .unwrap();
        assert_clean(&surface, &format!("{zoom}%"));
    }
}

#[gpui_kit::test]
fn branch_filters_hide_other_lines(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    click(cx, &fx, "graph-filter-toggle");
    assert!(exists(cx, &fx, "graph-filter-bar"));
    click(cx, &fx, "graph-filter-branch-feature");
    assert_eq!(row_oids(cx, &fx), [o.second.clone(), o.init.clone()]);
    click(cx, &fx, "graph-filter-all");
    assert_eq!(
        row_oids(cx, &fx),
        [o.feature.clone(), o.second.clone(), o.init.clone()]
    );
    // "All" again narrows to nothing but HEAD's history.
    click(cx, &fx, "graph-filter-all");
    click(cx, &fx, "graph-filter-branch-feature");
    assert_eq!(row_oids(cx, &fx), [o.feature.clone(), o.init.clone()]);
}

#[gpui_kit::test]
fn local_only_and_hide_remote_only_drop_remote_lines(cx: &mut TestAppContext) {
    let (dir, root, o) = repo();
    let (upstream, rx) = with_origin(&root);
    git(&root, &["fetch", "-q", "origin"]);
    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(row_oids(cx, &fx).contains(&rx));
    click(cx, &fx, "graph-filter-toggle");
    click(cx, &fx, "graph-filter-hide-remote");
    let rows = row_oids(cx, &fx);
    assert!(!rows.contains(&rx), "remote-x exists only on origin");
    assert!(rows.contains(&upstream), "origin/main has a local twin");
    click(cx, &fx, "graph-filter-hide-remote");
    click(cx, &fx, "graph-filter-local");
    assert_eq!(
        row_oids(cx, &fx),
        [o.feature.clone(), o.second.clone(), o.init.clone()]
    );
}

#[gpui_kit::test]
fn a_file_path_filter_keeps_only_commits_touching_it(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    click(cx, &fx, "graph-filter-toggle");
    // The branch search has focus on open (`autofocus`); the path field is clicked.
    click(cx, &fx, "graph-path-filter");
    type_text(cx, &fx, "f.txt");
    assert_eq!(row_oids(cx, &fx), std::slice::from_ref(&o.feature));
    assert_eq!(texts_in(cx, &fx, "graph-header-message"), ["Path: f.txt"]);
}

// ── Palette ─────────────────────────────────────────────────────────────────

#[gpui_kit::test]
fn the_palette_offers_live_git_targets_only_with_a_graph(cx: &mut TestAppContext) {
    let (fx, o) = fixture(cx);
    keys(cx, &fx, "ctrl-shift-p");
    type_text(cx, &fx, "checkout branch feature");
    assert!(!picker_labels(cx, &fx)
        .iter()
        .any(|l| l.starts_with("Git: Checkout Branch")));
    press(cx, &fx, "escape");

    run(cx, &fx, CommandId::GitShowGraph);
    keys(cx, &fx, "ctrl-shift-p");
    type_text(cx, &fx, "checkout branch feature");
    assert_eq!(
        picker_selected(cx, &fx).as_deref(),
        Some("Git: Checkout Branch feature")
    );
    press(cx, &fx, "enter");
    assert_eq!(head_branch(&fx.root), "feature");
    // Focus returns to the graph, so its keys and the palette work again.
    keys(cx, &fx, "ctrl-shift-p");
    let short = &o.init[..7];
    type_text(cx, &fx, &format!("jump to commit {short}"));
    assert_eq!(
        picker_selected(cx, &fx),
        Some(format!("Git: Jump to Commit {short} \u{2014} init"))
    );
    press(cx, &fx, "enter");
    assert_eq!(selected(cx, &fx).as_deref(), Some(o.init.as_str()));
    assert_eq!(texts_in(cx, &fx, "graph-detail"), ["A", "A a.txt"]);
}

#[gpui_kit::test]
fn an_open_palette_updates_its_targets_and_keeps_the_highlight(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    keys(cx, &fx, "ctrl-shift-p");
    type_text(cx, &fx, "checkout branch");
    press(cx, &fx, "down");
    let before = picker_selected(cx, &fx).expect("a highlighted row");
    assert!(!picker_labels(cx, &fx).contains(&"Git: Checkout Branch aaa".to_string()));
    git(&fx.root, &["branch", "aaa"]);
    repo_changed(cx, &fx);
    assert!(
        picker_labels(cx, &fx).contains(&"Git: Checkout Branch aaa".to_string()),
        "the new branch appears while the palette is open"
    );
    assert_eq!(picker_selected(cx, &fx), Some(before), "highlight kept");
}

// ── Long histories ──────────────────────────────────────────────────────────

#[gpui_kit::test]
fn long_histories_load_in_pages_as_the_list_scrolls(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["config", "user.name", "t"]);
    git(&root, &["config", "user.email", "t@t"]);
    let total = 750;
    let mut stream = String::new();
    for i in 0..total {
        let msg = format!("c{i}");
        stream.push_str(&format!(
            "commit refs/heads/main\nmark :{}\ncommitter t <t@t> {} +0000\ndata {}\n{}\n",
            i + 1,
            T0 + i as i64,
            msg.len(),
            msg
        ));
        if i > 0 {
            stream.push_str(&format!("from :{i}\n"));
        }
        stream.push('\n');
    }
    let mut child = Command::new("git")
        .current_dir(&root)
        .args(["fast-import", "--quiet"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write as _;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stream.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
    git(&root, &["reset", "-q", "--hard", "main"]);
    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    let first = row_oids(cx, &fx).len();
    assert!(first < total, "the first page is partial ({first})");
    for _ in 0..10 {
        press(cx, &fx, "end");
    }
    let rows = row_oids(cx, &fx);
    assert_eq!(rows.len(), total, "scrolling to the end loads the rest");
    let last = rows.last().unwrap().clone();
    assert_eq!(texts_in(cx, &fx, &row(&last))[0], "c0");
}

/// AUD-8 (`GitGraphView.svelte:714-721`, #433): while the next page loads,
/// a 28px "Loading more…" row with its spinner follows the last row; it
/// goes when the page lands.
#[gpui_kit::test]
fn a_loading_more_row_follows_the_last_row_while_the_next_page_loads(cx: &mut TestAppContext) {
    let (dir, root, _) = linear_repo(750);
    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    assert_eq!(row_oids(cx, &fx).len(), 300, "one page");
    assert!(!exists(cx, &fx, "git-graph-loading-more"));

    // The first End selects the newest commit; the next reaches the page
    // boundary. The page is read off the UI thread, so the frame drawn
    // before the executor runs it shows the row.
    press(cx, &fx, "end");
    assert!(!exists(cx, &fx, "git-graph-loading-more"));
    cx.update_window(fx.handle, |_, w, cx| w.press("end", cx))
        .unwrap();
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
    assert_eq!(
        texts_in(cx, &fx, "git-graph-loading-more"),
        ["Loading more\u{2026}"]
    );
    assert!(exists(cx, &fx, "git-graph-loading-more-spinner"));
    let last = row_oids(cx, &fx).last().unwrap().clone();
    let (last, more) = (
        bounds_of(cx, &fx, &row(&last)),
        bounds_of(cx, &fx, "git-graph-loading-more"),
    );
    // (The selected last row's inline details sit between them.)
    assert!(
        more.top() >= last.bottom(),
        "after the last row: {more:?} after {last:?}"
    );
    assert!((more.size.height - px(28.)).abs() < px(0.5), "{more:?}");

    settle(cx, &fx);
    assert_eq!(row_oids(cx, &fx).len(), 600, "the page landed");
    assert!(
        !exists(cx, &fx, "git-graph-loading-more"),
        "and the row went"
    );
}

#[gpui_kit::test]
fn hiding_the_graph_mid_operation_keeps_its_undo(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    let g = graph(cx, &fx);
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    cx.update_window(fx.handle, |_, w, cx| {
        g.update(cx, |g, cx| {
            g.run_op(
                GraphOp::DeleteBranch {
                    name: "feature".into(),
                    force: true,
                },
                cx,
            )
        });
        pane.update(cx, |p, cx| p.toggle_graph(w, cx));
    })
    .unwrap();
    drop(g);
    settle(cx, &fx);
    assert!(!exists(cx, &fx, "git-graph"));
    assert!(!ref_exists(&fx.root, "refs/heads/feature"));
    run(cx, &fx, CommandId::GitShowGraph);
    keys(cx, &fx, "ctrl-z");
    click(cx, &fx, "graph-undo-confirm");
    assert_eq!(rev(&fx.root, "feature"), o.feature, "restored");
}

// ── Batch GG: inline detail, diffs, overflow, long paths, commit panel ──────

fn open_sized(cx: &mut TestAppContext, dir: TempDir, root: PathBuf, w: f32, h: f32) -> Fixture {
    let start = s(&root);
    let watcher = ManualWatcher::default();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.settings.enable_git_graph = true;
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(w), px(h)),
        };
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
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

fn bounds_of(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Bounds<gpui_kit::Pixels> {
    let id = id.to_string();
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
        .expect("element painted")
}

fn right_click(cx: &mut TestAppContext, fx: &Fixture, id: &str) {
    let id = ElementId::from(SharedString::from(id.to_string()));
    cx.update_window(fx.handle, |_, w, cx| w.right_click(id, cx))
        .unwrap();
    settle(cx, fx);
}

fn set_zoom(cx: &mut TestAppContext, fx: &Fixture, zoom: u32) {
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
    settle(cx, fx);
}

fn collect_graph_surface(
    cx: &mut TestAppContext,
    fx: &Fixture,
    name: &str,
) -> common::layout::Surface {
    use common::layout::{Axis, Rect, Role};
    let box_b = bounds_of(cx, fx, "git-graph");
    let hdr_b = bounds_of(cx, fx, "graph-header");
    let content = Bounds {
        origin: box_b.origin,
        size: size(box_b.size.width.max(hdr_b.size.width), box_b.size.height),
    };
    cx.update_window(fx.handle, |_, w, _| {
        common::layout::collect(w, name, &["git-graph"], Rect::of(content), Axis::Y, |id| {
            if id.starts_with("graph-row-") || id.starts_with("graph-file-") || id == "graph-header"
            {
                Some(Role::Item)
            } else if id.starts_with("graph-ref-")
                || id.starts_with("graph-status-")
                || id.starts_with("graph-author-")
                || id.starts_with("graph-date-")
                || id.starts_with("graph-oid-")
                || id.starts_with("graph-parent-")
                || id.starts_with("graph-header-")
            {
                Some(Role::Part)
            } else {
                None
            }
        })
    })
    .unwrap()
}

fn drag_handle_x(cx: &mut TestAppContext, fx: &Fixture, id: &str, dx: f32, release: bool) {
    use gpui_kit::InputEvent as _;
    let b = bounds_of(cx, fx, id);
    let start = b.center();
    let end = Point::new(start.x + px(dx), start.y);
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(
            gpui_kit::MouseDownEvent {
                button: gpui_kit::MouseButton::Left,
                position: start,
                modifiers: gpui_kit::Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        w.dispatch_event(
            gpui_kit::MouseMoveEvent {
                position: end,
                pressed_button: Some(gpui_kit::MouseButton::Left),
                modifiers: gpui_kit::Modifiers::default(),
            }
            .to_platform_input(),
            cx,
        );
        if release {
            w.dispatch_event(
                gpui_kit::MouseUpEvent {
                    button: gpui_kit::MouseButton::Left,
                    position: end,
                    modifiers: gpui_kit::Modifiers::default(),
                    click_count: 1,
                }
                .to_platform_input(),
                cx,
            );
        }
    })
    .unwrap();
    settle(cx, fx);
}

/// `toggleFileDiff` (#366): with the preview pane open a committed file's
/// diff opens there, read-only (a "commit abc1234" badge and Close alone),
/// instead of inline; Close puts it away, and with the preview closed the
/// inline diff is back.
#[gpui_kit::test]
fn a_commit_file_diff_opens_in_the_preview_when_it_is_open(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_preview_pane = true));
    settle(cx, &fx);
    click(cx, &fx, &row(&o.feature));
    click(cx, &fx, "graph-file-f.txt");
    assert!(!exists(cx, &fx, "graph-file-diff"), "not inline");
    let (target, lines) = fx.ws.read_with(cx, |ws, cx| {
        let p = ws.preview().read(cx);
        (p.diff_target().cloned(), p.diff_lines())
    });
    let target = target.expect("the preview shows the diff");
    assert_eq!(target.path, "f.txt");
    assert_eq!(target.commit.as_deref(), Some(o.feature.as_str()));
    assert!(lines.contains(&"+f".to_string()), "{lines:?}");
    // The workspace re-checks the preview on any pane change: a commit's
    // diff needs no Source Control panel to stay.
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |_, cx| cx.notify())
    });
    settle(cx, &fx);
    assert!(
        fx.ws
            .read_with(cx, |ws, cx| ws.preview().read(cx).diff_target().is_some()),
        "still shown"
    );
    let short: String = o.feature.chars().take(7).collect();
    assert_eq!(
        texts_in(cx, &fx, "diff-commit"),
        [format!("commit {short}")]
    );
    assert_eq!(texts_in(cx, &fx, "diff-actions"), ["Close"]);
    click(cx, &fx, "diff-close");
    assert!(fx
        .ws
        .read_with(cx, |ws, cx| ws.preview().read(cx).diff_target().is_none()));
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_preview_pane = false));
    settle(cx, &fx);
    click(cx, &fx, "graph-file-f.txt");
    assert!(
        exists(cx, &fx, "graph-file-diff"),
        "inline without the preview"
    );
    click(cx, &fx, "graph-file-f.txt");
    // Another window hides its pane while this one keeps its own open
    // (#2110): the diff still goes to this window's preview.
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_preview_pane = true));
    cx.update(|cx| {
        AppState::pin_panels(cx, None);
        AppState::update_settings(cx, |s| s.show_preview_pane = false);
    });
    settle(cx, &fx);
    click(cx, &fx, "graph-file-f.txt");
    assert!(!exists(cx, &fx, "graph-file-diff"), "not inline");
    assert!(
        fx.ws
            .read_with(cx, |ws, cx| ws.preview().read(cx).diff_target().is_some()),
        "this window's preview shows it"
    );
}

#[gpui_kit::test]
fn inline_detail_expands_under_clicked_row_and_toggles_file_diff_and_metadata(
    cx: &mut TestAppContext,
) {
    let (fx, o) = shown(cx);

    // Clicking row 0 opens inline detail directly beneath it and above row 1 (#221).
    click(cx, &fx, &row(&o.feature));
    assert!(exists(cx, &fx, "graph-detail"));
    let r0 = bounds_of(cx, &fx, &row(&o.feature));
    let det = bounds_of(cx, &fx, "graph-detail");
    let r1 = bounds_of(cx, &fx, &row(&o.second));
    assert!(
        det.top() >= r0.bottom() - px(1.),
        "detail starts under clicked row: det={det:?} r0={r0:?}"
    );
    assert!(
        det.bottom() <= r1.top() + px(1.),
        "detail sits above the following row: det={det:?} r1={r1:?}"
    );

    // Metadata is hidden by default; toggling via header menu reveals it and persists.
    assert!(!exists(cx, &fx, "graph-detail-meta"));
    right_click(cx, &fx, "graph-header");
    assert!(exists(cx, &fx, "graph-column-menu"));
    click(cx, &fx, "graph-toggle-detail-meta");
    assert!(exists(cx, &fx, "graph-detail-meta"));
    let meta_texts = texts_in(cx, &fx, "graph-detail-meta");
    assert!(meta_texts.iter().any(|t| t.contains(&o.feature)));
    assert!(meta_texts.iter().any(|t| t.starts_with("Parents:")));
    assert!(meta_texts.iter().any(|t| t.starts_with("Author:")));
    assert!(meta_texts.iter().any(|t| t.starts_with("Date:")));
    // Dismiss menu and toggle inline monospace diff for f.txt (#221, #499).
    press(cx, &fx, "escape");
    click(cx, &fx, "graph-file-f.txt");
    assert!(exists(cx, &fx, "graph-file-diff"));
    assert!(exists(cx, &fx, "graph-file-diff-lines"));
    let diff_texts = texts_in(cx, &fx, "graph-file-diff-lines");
    assert!(
        diff_texts.iter().any(|t| t.contains("+f")),
        "inline diff shows added line: {diff_texts:?}"
    );
    // Clicking the file again collapses the diff.
    click(cx, &fx, "graph-file-f.txt");
    assert!(!exists(cx, &fx, "graph-file-diff"));

    // Clicking the same row again collapses the inline detail.
    click(cx, &fx, &row(&o.feature));
    assert!(!exists(cx, &fx, "graph-detail"));

    // Reopening the graph preserves show_detail_meta, and merge commits show
    // "merge of 2 parents" with stretched lane geometry (#390).
    git(
        &fx.root,
        &["merge", "--no-ff", "-m", "merge feature", "feature"],
    );
    let merge_oid = rev(&fx.root, "HEAD");
    repo_changed(cx, &fx);
    run(cx, &fx, CommandId::GitShowGraph);
    run(cx, &fx, CommandId::GitShowGraph);
    click(cx, &fx, &row(&merge_oid));
    assert!(exists(cx, &fx, "graph-detail-meta"));
    let merge_meta = texts_in(cx, &fx, "graph-detail-meta");
    assert!(
        merge_meta.iter().any(|t| t.contains("merge of 2 parents")),
        "merge parent note missing: {merge_meta:?}"
    );
    let surface = collect_graph_surface(cx, &fx, "git graph expanded merge detail");
    common::layout::assert_clean(&surface, "git graph expanded merge detail");
}

/// PIX-4(d): `.meta-line { word-break: break-all }`
/// (`GitGraphCommitDetail.svelte`): the 40-digit hash fills the row after
/// `Commit: ` and breaks inside itself, where word wrapping would move the
/// whole hash below the label and take a row more.
#[gpui_kit::test]
fn the_commit_hash_line_breaks_inside_the_hash_as_break_all_does(cx: &mut TestAppContext) {
    let (dir, root, o) = repo();
    let fx = open_sized(cx, dir, root, 1280., 720.);
    run(cx, &fx, CommandId::GitShowGraph);
    click(cx, &fx, &row(&o.feature));
    right_click(cx, &fx, "graph-header");
    click(cx, &fx, "graph-toggle-detail-meta");
    press(cx, &fx, "escape");
    let want = ElementId::from(SharedString::from("graph-detail-meta"));
    let texts = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| t.path().contains(&want))
                .map(|t| (t.text().to_string(), t.bounds(), t.font_size()))
                .collect::<Vec<_>>()
        })
        .unwrap();
    let line = |head: &str| {
        texts
            .iter()
            .find(|(t, ..)| t.starts_with(head))
            .unwrap_or_else(|| panic!("{head} line in {texts:?}"))
            .clone()
    };
    let (commit, bounds, size) = line("Commit: ");
    let one_row = line("Date: ").1.size.height;
    // The test text system advances every ASCII glyph 0.6em.
    let cols = (f32::from(bounds.size.width) / (f32::from(size) * 0.6)).floor() as usize;
    let filled = commit.len().div_ceil(cols);
    let by_words = 1 + (commit.len() - "Commit: ".len()).div_ceil(cols);
    assert_ne!(
        filled, by_words,
        "the box tells the two apart: {cols} columns"
    );
    assert_eq!(
        (bounds.size.height / one_row).round() as usize,
        filled,
        "{commit:?} in {cols} columns"
    );
}

/// `git-graph-detail-layout.spec.ts`: a merge's details with their
/// metadata open sit flush under the row, the next row 6px below them,
/// and every vertex stays on its row (RN-5).
#[gpui_kit::test]
fn expanded_commit_metadata_keeps_rows_and_vertices_aligned(cx: &mut TestAppContext) {
    let (dir, root, o) = repo();
    git_env(
        &root,
        &[
            "merge",
            "--no-ff",
            "-q",
            "-m",
            "Merge feature into main",
            "feature",
        ],
        Some(T0 + 300),
    );
    let merge = rev(&root, "HEAD");
    let fx = open_sized(cx, dir, root, 1280., 720.);
    run(cx, &fx, CommandId::GitShowGraph);
    click(cx, &fx, &row(&merge));
    right_click(cx, &fx, "graph-header");
    click(cx, &fx, "graph-toggle-detail-meta");
    press(cx, &fx, "escape");
    assert!(texts_in(cx, &fx, "graph-detail-meta")
        .iter()
        .any(|t| t.contains("merge of 2 parents")));
    let oids = [
        merge.as_str(),
        o.feature.as_str(),
        o.second.as_str(),
        o.init.as_str(),
    ];
    let off =
        common::graph::expansion_misalignment(cx, fx.handle, &merge, "graph-detail", &oids, 1.);
    assert!(off <= 1., "commit details misaligned by {off}px");
}

#[gpui_kit::test]
fn changed_files_overflow_stays_bounded_and_scrolls_to_last_file(cx: &mut TestAppContext) {
    let (dir, root, _) = repo();
    for i in 0..28 {
        let name = if i == 27 {
            "z27-last.txt".to_string()
        } else {
            format!("f{i:02}.txt")
        };
        fs::write(root.join(&name), format!("line {i}\n")).unwrap();
    }
    git(&root, &["add", "-A"]);
    git_env(&root, &["commit", "-q", "-m", "many files"], Some(T0 + 300));
    let many = rev(&root, "HEAD");

    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    click(cx, &fx, &row(&many));
    assert!(exists(cx, &fx, "graph-detail-files"));

    let list_bounds = bounds_of(cx, &fx, "graph-detail-files");
    assert!(
        list_bounds.size.height <= px(330.),
        "changed-files list must stay bounded (#510): {list_bounds:?}"
    );
    // `.detail-files { overflow-y: auto }` under the global 8px bar: the
    // bar shows over the list's right edge and the rows leave its gutter.
    // A committed `.detail-file` is `width: 100%; margin: 0 -4px` in its
    // `<li>`: shifted 4px left, so it ends 4px short of the gutter.
    let strip = cx
        .update_window(fx.handle, |_, w, _| {
            w.within("graph-detail-files-vbar")
                .find("scrollbar-strip")
                .bounds()
        })
        .unwrap();
    let first = bounds_of(cx, &fx, "graph-file-f00.txt");
    assert!(
        (strip.right() - list_bounds.right()).abs() <= px(0.5)
            && (first.left() - (list_bounds.left() - px(4.))).abs() <= px(0.5)
            && (first.right() - (strip.left() - px(4.))).abs() <= px(0.5),
        "bar over the list's right edge, rows clear of it: strip={strip:?} list={list_bounds:?} row={first:?}"
    );
    let g = graph(cx, &fx);
    cx.update_window(fx.handle, |_, _, cx| {
        g.update(cx, |g, cx| {
            g.scroll_detail_files_to_bottom();
            cx.notify();
        });
    })
    .unwrap();
    settle(cx, &fx);
    assert!(exists(cx, &fx, "graph-file-z27-last.txt"));
    let last_bounds = bounds_of(cx, &fx, "graph-file-z27-last.txt");
    assert!(
        last_bounds.bottom() <= list_bounds.bottom() + px(2.),
        "scrolling to bottom reveals final file: last={last_bounds:?} list={list_bounds:?}"
    );
}

#[gpui_kit::test]
fn long_file_names_stay_single_line_at_wide_and_narrow_windows(cx: &mut TestAppContext) {
    let deep = "alpha/beta/gamma/delta/epsilon/zeta/eta/theta/iota/kappa/final-report-2026.md";
    for width in [1280., 700.] {
        let (dir, root, _) = repo();
        let target = root.join(deep);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        let oid = commit(&root, deep, "hello\n", "deep path", T0 + 300);
        let fx = open_sized(cx, dir, root, width, 760.);
        run(cx, &fx, CommandId::GitShowGraph);
        click(cx, &fx, &row(&oid));
        let row_b = bounds_of(cx, &fx, &format!("graph-file-{deep}"));
        let name_b = bounds_of(cx, &fx, &format!("graph-file-name-{deep}"));
        let list_b = bounds_of(cx, &fx, "graph-detail-files");
        assert!(
            row_b.size.height <= px(25.),
            "single line at {width}px: {row_b:?}"
        );
        assert!(
            name_b.right() <= list_b.right() + px(2.),
            "basename stays inside detail column at {width}px: name={name_b:?} list={list_b:?}"
        );
        let surface = collect_graph_surface(cx, &fx, &format!("long file path at {width}px"));
        common::layout::assert_clean(&surface, &format!("long file path at {width}px"));
    }
}

/// TXT-R6: the inline commit box is a `<textarea rows="2">`
/// (`GitGraphCommitDetail.svelte`), so the spaces that end its rows hang
/// (`white-space: pre-wrap`).
#[gpui_kit::test]
fn the_commit_boxs_spaces_hang_as_a_textareas(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    fs::write(fx.root.join("a.txt"), "a\nmodified\n").unwrap();
    repo_changed(cx, &fx);
    click(
        cx,
        &fx,
        &row(explorer_gpui::domain::git_graph::UNCOMMITTED_OID),
    );
    let input = graph(cx, &fx)
        .read_with(cx, |g, _| g.commit_message_input())
        .expect("commit textarea");
    common::textarea::assert_spaces_hang(cx, fx.handle, &input, "the commit box");
}

#[gpui_kit::test]
fn inline_commit_panel_stages_and_commits_from_uncommitted_row(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    fs::write(fx.root.join("a.txt"), "a\nmodified\n").unwrap();
    fs::write(fx.root.join("new.txt"), "brand new\n").unwrap();
    repo_changed(cx, &fx);

    click(
        cx,
        &fx,
        &row(explorer_gpui::domain::git_graph::UNCOMMITTED_OID),
    );
    assert!(exists(cx, &fx, "graph-commit-box"));
    let g = graph(cx, &fx);
    assert_eq!(g.read_with(cx, |g, _| g.commit_button_label()), "Commit");
    assert!(!g.read_with(cx, |g, cx| g.commit_enabled(cx)));

    // Inline working-tree diff opens when clicking a modified file.
    click(cx, &fx, "graph-file-a.txt");
    assert!(exists(cx, &fx, "graph-file-diff-lines"));
    assert!(texts_in(cx, &fx, "graph-file-diff-lines")
        .iter()
        .any(|t| t.contains("+modified")));

    // Stage a.txt -> moves to Staged Changes and updates Commit (1). The
    // button shows on its row's hover (GG3-5).
    hover_on(cx, &fx, "graph-file-a.txt");
    click(cx, &fx, "graph-stage-a.txt");
    assert!(exists(cx, &fx, "graph-unstage-a.txt"));
    assert_eq!(
        g.read_with(cx, |g, _| g.commit_button_label()),
        "Commit (1)"
    );
    assert!(
        !g.read_with(cx, |g, cx| g.commit_enabled(cx)),
        "still disabled while message is empty"
    );

    // Typing a message enables Commit (1), and clicking commits it into HEAD.
    let input = g
        .read_with(cx, |g, _| g.commit_message_input())
        .expect("commit textarea");
    cx.update_window(fx.handle, |_, w, cx| {
        input.update(cx, |s, cx| s.set_value("feat: inline commit", w, cx));
    })
    .unwrap();
    settle(cx, &fx);
    assert!(g.read_with(cx, |g, cx| g.commit_enabled(cx)));
    click(cx, &fx, "graph-commit-btn");
    assert_eq!(subject(&fx.root, "HEAD"), "feat: inline commit");
    let committed = rev(&fx.root, "HEAD");
    assert!(row_oids(cx, &fx).contains(&committed));

    // Uncommitted row stays expanded with remaining new.txt; stage it and commit via Ctrl+Enter.
    assert!(exists(cx, &fx, "graph-stage-new.txt"));
    hover_on(cx, &fx, "graph-file-new.txt");
    click(cx, &fx, "graph-stage-new.txt");
    let input2 = g
        .read_with(cx, |g, _| g.commit_message_input())
        .expect("fresh commit textarea");
    cx.update_window(fx.handle, |_, w, cx| {
        input2.update(cx, |s, cx| {
            s.set_value("feat: ctrl enter", w, cx);
            s.focus(w, cx);
        });
    })
    .unwrap();
    settle(cx, &fx);
    keys(cx, &fx, "ctrl-enter");
    assert_eq!(subject(&fx.root, "HEAD"), "feat: ctrl enter");
    assert!(
        !row_oids(cx, &fx)
            .iter()
            .any(|o| o == explorer_gpui::domain::git_graph::UNCOMMITTED_OID),
        "working tree is now clean"
    );
}

// ── PIX-1213 (b): the graph table as the WebView lays it out ───────────────

/// `GitGraphView.svelte` / `GitGraphCommitRow.svelte` / `GitGraphHeader.svelte`
/// at 100% zoom: the scroller reserves an 8px scrollbar gutter, rows and the
/// header start their message at `graphWidth + 20`, the inline card sits at
/// `graphWidth + 12` with a 12px right margin, rows are `--font-size-body`
/// (14px) and the Date column is `graphDateColumnDefault` wide.
#[gpui_kit::test]
fn the_graph_table_matches_the_webview_geometry(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    set_zoom(cx, &fx, 100);
    let root = bounds_of(cx, &fx, "git-graph");
    let header = bounds_of(cx, &fx, "graph-header");
    let gw = graph(cx, &fx).read_with(cx, |g, cx| g.effective_graph_width(cx));
    let near = |a: gpui_kit::Pixels, b: f32, what: &str| {
        assert!(
            (f32::from(a) - b).abs() <= 1.0,
            "{what}: {a:?} vs expected {b}"
        );
    };
    near(root.right() - header.right(), 8., "scrollbar gutter");
    near(
        bounds_of(cx, &fx, "graph-header-message").left() - header.left(),
        gw + 20.,
        "header message starts at graphWidth + 20",
    );
    near(
        bounds_of(cx, &fx, &row(&o.feature)).left() - header.left(),
        0.,
        "rows span the table",
    );
    near(
        bounds_of(cx, &fx, &format!("graph-date-{}", o.feature))
            .size
            .width,
        explorer_gpui::domain::git_graph::date_column_default(
            explorer_gpui::model::git_graph::system_date_locale(),
        ),
        "date column default",
    );
    // Body type: the date's line box at 14px, not the 12px of the first port.
    let oid_text = cx
        .update_window(fx.handle, |_, w, _| {
            let want = ElementId::from(SharedString::from(format!("graph-date-{}", o.feature)));
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|t| t.path().contains(&want))
                .map(|t| t.bounds())
        })
        .unwrap()
        .expect("oid text");
    assert!(
        (f32::from(oid_text.size.height) - 21.).abs() < 1.,
        "row text is body-sized (14px), got line box {:?}",
        oid_text.size
    );

    // The inline card.
    click(cx, &fx, &row(&o.feature));
    let card = bounds_of(cx, &fx, "graph-detail");
    near(card.left() - header.left(), gw + 12., "card margin-left");
    near(header.right() - card.right(), 12., "card margin-right");
    // `.detail-meta-col`: 300px but at most 40% of the card's content box.
    let inner = f32::from(card.size.width) - 2. * 14. - 2.;
    let message = bounds_of(cx, &fx, "graph-detail-message").size.width;
    assert!(
        f32::from(message) <= (0.4 * inner).min(300.) + 1.,
        "message column {message:?} within 40% of {inner}"
    );
}

// ── Batch GG: header layout, column menu, zoom alignment, resize ────────────

#[gpui_kit::test]
fn header_columns_align_across_zooms_parent_toggle_and_horizontal_scroll(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);

    // Parent column is hidden by default; toggle it on from the header column menu.
    assert!(!exists(cx, &fx, "graph-header-parent"));
    right_click(cx, &fx, "graph-header");
    click(cx, &fx, "graph-col-parent");
    press(cx, &fx, "escape");
    assert!(exists(cx, &fx, "graph-header-parent"));
    assert_eq!(
        texts_in(cx, &fx, &format!("graph-parent-{}", o.second)),
        [o.init[..7].to_string()]
    );
    assert_eq!(
        texts_in(cx, &fx, &format!("graph-parent-{}", o.init)),
        ["\u{2014}"]
    );

    // Column alignment holds at 80%, 100%, and 150% zoom.
    for zoom in [80, 100, 150] {
        set_zoom(cx, &fx, zoom);
        for (hdr, cell) in [
            ("graph-header-author", format!("graph-author-{}", o.feature)),
            ("graph-header-date", format!("graph-date-{}", o.feature)),
            ("graph-header-commit", format!("graph-oid-{}", o.feature)),
            ("graph-header-parent", format!("graph-parent-{}", o.feature)),
        ] {
            let hb = bounds_of(cx, &fx, hdr);
            let cb = bounds_of(cx, &fx, &cell);
            assert!(
                (hb.left() - cb.left()).abs() < px(2.) && (hb.right() - cb.right()).abs() < px(2.),
                "column {hdr} misaligned at {zoom}%: hdr={hb:?} cell={cb:?}"
            );
        }
    }
    set_zoom(cx, &fx, 100);

    // Narrow window + wide gutter + Parent column enables horizontal scroll;
    // header and rows scroll together, and hiding columns clamps scrollLeft.
    let (dir, root, o2) = repo();
    let fx_narrow = open_sized(cx, dir, root, 620., 760.);
    cx.update(|cx| {
        AppState::update_store(cx, |s| {
            s.git_graph.graph_width = Some(360.0);
            s.git_graph.show_parent = true;
        });
    });
    run(cx, &fx_narrow, CommandId::GitShowGraph);
    let gn = graph(cx, &fx_narrow);
    let max_x = gn.read_with(cx, |g, _| g.horizontal_max_scroll());
    assert!(max_x > 10.0, "expected horizontal overflow, got {max_x}");
    cx.update_window(fx_narrow.handle, |_, _, cx| {
        gn.update(cx, |g, cx| g.set_horizontal_scroll(max_x, cx));
    })
    .unwrap();
    settle(cx, &fx_narrow);
    let hb = bounds_of(cx, &fx_narrow, "graph-header-parent");
    let cb = bounds_of(cx, &fx_narrow, &format!("graph-parent-{}", o2.feature));
    assert!(
        (hb.left() - cb.left()).abs() < px(2.),
        "header and row stay aligned when horizontally scrolled"
    );
    // Hiding columns clamps horizontal scroll back within the narrower bounds.
    right_click(cx, &fx_narrow, "graph-header-parent");
    click(cx, &fx_narrow, "graph-col-author");
    click(cx, &fx_narrow, "graph-col-date");
    click(cx, &fx_narrow, "graph-col-parent");
    press(cx, &fx_narrow, "escape");
    let left_after = gn.read_with(cx, |g, _| g.horizontal_scroll_left());
    let max_after = gn.read_with(cx, |g, _| g.horizontal_max_scroll());
    assert!(
        left_after <= max_after + 1.0,
        "scrollLeft clamped after hiding columns: left={left_after} max={max_after}"
    );
}

/// #2146 (4): a table that fits has nothing to scroll sideways, and so no
/// horizontal bar, at fractional zooms (the WebView sized its body to the
/// integer `clientWidth`, 894 against a 893.4px box at 1600px and 140%).
#[gpui_kit::test]
fn a_table_that_fits_never_scrolls_sideways_at_a_fractional_zoom(cx: &mut TestAppContext) {
    let (dir, root, _) = repo();
    let fx = open_sized(cx, dir, root, 1600., 1000.);
    run(cx, &fx, CommandId::GitShowGraph);
    let g = graph(cx, &fx);
    for zoom in [100u32, 110, 125, 133, 140, 150] {
        set_zoom(cx, &fx, zoom);
        let max_x = g.read_with(cx, |g, _| g.horizontal_max_scroll());
        assert_eq!(max_x, 0., "{zoom}%: overflows by {max_x}px");
    }
}

#[gpui_kit::test]
fn gutter_and_column_resize_drag_keyboard_zoom_and_retire(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    let g = graph(cx, &fx);
    let auto_w = g.read_with(cx, |g, cx| g.effective_graph_width(cx));
    assert_eq!(auto_w, 28.0, "auto gutter width = max(2, lanes) * 14");

    // Drag handle-graph at 80% zoom (+40 screen px => +50 design px) and persist.
    set_zoom(cx, &fx, 80);
    drag_handle_x(cx, &fx, "handle-graph", 40.0, true);
    let after_80 = g.read_with(cx, |g, cx| g.effective_graph_width(cx));
    assert!(
        (after_80 - (auto_w + 50.0)).abs() < 2.0,
        "zoom-aware graph drag: expected {}, got {after_80}",
        auto_w + 50.0
    );

    // Drag handle-graph at 150% zoom (+60 screen px => +40 design px).
    set_zoom(cx, &fx, 150);
    drag_handle_x(cx, &fx, "handle-graph", 60.0, true);
    let after_150 = g.read_with(cx, |g, cx| g.effective_graph_width(cx));
    assert!(
        (after_150 - (after_80 + 40.0)).abs() < 2.0,
        "150% zoom drag: expected {}, got {after_150}",
        after_80 + 40.0
    );

    // Inverted drag on handle-author: dragging left (-30px at 100%) widens Author by +30px.
    set_zoom(cx, &fx, 100);
    let author_before = g.read_with(cx, |g, cx| g.effective_author_width(cx));
    drag_handle_x(cx, &fx, "handle-author", -30.0, true);
    let author_after = g.read_with(cx, |g, cx| g.effective_author_width(cx));
    assert!(
        (author_after - (author_before + 30.0)).abs() < 2.0,
        "inverted author drag: before={author_before} after={author_after}"
    );

    // Closing mid-drag (no mouse-up) must NOT persist the transient width.
    let saved_before = g.read_with(cx, |g, cx| g.effective_graph_width(cx));
    drag_handle_x(cx, &fx, "handle-graph", 120.0, false);
    run(cx, &fx, CommandId::GitShowGraph);
    run(cx, &fx, CommandId::GitShowGraph);
    let g2 = graph(cx, &fx);
    assert!(
        (g2.read_with(cx, |g, cx| g.effective_graph_width(cx)) - saved_before).abs() < 1.0,
        "retiring mid-drag did not persist uncommitted width"
    );
    assert!(
        (g2.read_with(cx, |g, cx| g.effective_author_width(cx)) - author_after).abs() < 1.0,
        "committed author width persisted across reopen"
    );

    // Keyboard resize on handle-graph preserves commit selection.
    click(cx, &fx, &row(&o.second));
    assert_eq!(selected(cx, &fx).as_deref(), Some(o.second.as_str()));
    cx.update_window(fx.handle, |_, w, cx| {
        g2.update(cx, |g, cx| g.focus_resize_handle("graph", w, cx));
    })
    .unwrap();
    settle(cx, &fx);
    press(cx, &fx, "right");
    assert!(
        (g2.read_with(cx, |g, cx| g.effective_graph_width(cx)) - (saved_before + 10.0)).abs() < 1.0
    );
    press(cx, &fx, "home");
    assert!((g2.read_with(cx, |g, cx| g.effective_graph_width(cx)) - 28.0).abs() < 1.0);
    press(cx, &fx, "end");
    assert!((g2.read_with(cx, |g, cx| g.effective_graph_width(cx)) - 800.0).abs() < 1.0);
    assert_eq!(
        selected(cx, &fx).as_deref(),
        Some(o.second.as_str()),
        "keyboard resize preserves selected commit"
    );
}

// ── Batch GG: branch status, base-update muting, lineage tracing ────────────

#[gpui_kit::test]
fn branch_status_badges_are_trunk_aware_and_independent_of_merge_muting(cx: &mut TestAppContext) {
    let (dir, root, o) = repo();
    // Create a merged branch whose tip is an ancestor of main, via a real merge.
    git(&root, &["switch", "-q", "-c", "done-topic", &o.init]);
    commit(&root, "done.txt", "done\n", "topic commit", T0 + 250);
    git(&root, &["switch", "-q", "main"]);
    git(
        &root,
        &["merge", "--no-ff", "-m", "merge done-topic", "done-topic"],
    );
    let merge_oid = rev(&root, "HEAD");

    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);

    // Trunk-aware classification (#1081): done-topic gets "merged"; main & feature get none.
    assert!(exists(cx, &fx, "graph-status-done-topic"));
    assert_eq!(texts_in(cx, &fx, "graph-status-done-topic"), ["merged"]);
    assert!(!exists(cx, &fx, "graph-status-main"));
    assert!(!exists(cx, &fx, "graph-status-feature"));

    // Inject squashed & stale statuses to cover all three badges.
    let g = graph(cx, &fx);
    cx.update_window(fx.handle, |_, _, cx| {
        g.update(cx, |g, cx| {
            let mut snap = explorer_gpui::model::git_graph::BranchStatusSnapshot {
                trunk: Some("main".into()),
                ..Default::default()
            };
            snap.statuses.insert(
                "done-topic".into(),
                explorer_gpui::domain::git_graph::BranchStatus::Merged,
            );
            snap.statuses.insert(
                "feature".into(),
                explorer_gpui::domain::git_graph::BranchStatus::SquashMerged,
            );
            g.set_branch_statuses(snap, cx);
        });
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(texts_in(cx, &fx, "graph-status-feature"), ["squashed"]);

    // Status badges never dim the branch row; merge muting toggles independently.
    assert_eq!(
        g.read_with(cx, |g, cx| g.row_text_opacity(&o.feature, cx)),
        Some(1.0)
    );
    assert_eq!(
        g.read_with(cx, |g, cx| g.row_text_opacity(&merge_oid, cx)),
        Some(0.5)
    );
    right_click(cx, &fx, "graph-header");
    click(cx, &fx, "graph-toggle-mute-merges");
    press(cx, &fx, "escape");
    assert_eq!(
        g.read_with(cx, |g, cx| g.row_text_opacity(&merge_oid, cx)),
        Some(1.0)
    );
    assert!(
        exists(cx, &fx, "graph-status-done-topic") && exists(cx, &fx, "graph-status-feature"),
        "toggling merge muting never alters branch status badges"
    );
}

#[gpui_kit::test]
fn base_update_merge_muting_is_independent_and_persists(cx: &mut TestAppContext) {
    let (dir, root, o) = repo();
    // Merge main into feature => base-update housekeeping merge on feature's PR.
    git(&root, &["switch", "-q", "feature"]);
    git(
        &root,
        &["merge", "--no-ff", "-m", "Merge main into feature", "main"],
    );
    let base_update_oid = rev(&root, "HEAD");
    // Separate normal merge on main.
    git(&root, &["switch", "-q", "-c", "side", &o.init]);
    commit(&root, "side.txt", "side\n", "side work", T0 + 260);
    git(&root, &["switch", "-q", "main"]);
    git(
        &root,
        &["merge", "--no-ff", "-m", "Merge side into main", "side"],
    );
    let regular_merge_oid = rev(&root, "HEAD");

    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    let g = graph(cx, &fx);
    cx.update_window(fx.handle, |_, _, cx| {
        g.update(cx, |g, cx| {
            g.set_open_prs(
                vec![explorer_gpui::domain::git_graph::OpenPrBase {
                    number: 1,
                    head_ref: "feature".into(),
                    base_ref: "main".into(),
                    base_remote: None,
                }],
                cx,
            );
        });
    })
    .unwrap();
    settle(cx, &fx);

    assert_eq!(
        g.read_with(cx, |g, cx| g.row_text_opacity(&base_update_oid, cx)),
        Some(0.32)
    );
    assert_eq!(
        g.read_with(cx, |g, cx| g.row_text_opacity(&regular_merge_oid, cx)),
        Some(0.5)
    );

    // Turning off generic merge muting leaves base-update muting active.
    right_click(cx, &fx, "graph-header");
    click(cx, &fx, "graph-toggle-mute-merges");
    assert_eq!(
        g.read_with(cx, |g, cx| g.row_text_opacity(&regular_merge_oid, cx)),
        Some(1.0)
    );
    assert_eq!(
        g.read_with(cx, |g, cx| g.row_text_opacity(&base_update_oid, cx)),
        Some(0.32)
    );

    // Turning off base-update merge muting restores 1.0 and persists across reopen.
    click(cx, &fx, "graph-toggle-mute-base-update-merges");
    press(cx, &fx, "escape");
    assert_eq!(
        g.read_with(cx, |g, cx| g.row_text_opacity(&base_update_oid, cx)),
        Some(1.0)
    );
    run(cx, &fx, CommandId::GitShowGraph);
    run(cx, &fx, CommandId::GitShowGraph);
    let g2 = graph(cx, &fx);
    cx.update_window(fx.handle, |_, _, cx| {
        g2.update(cx, |g, cx| {
            g.set_open_prs(
                vec![explorer_gpui::domain::git_graph::OpenPrBase {
                    number: 1,
                    head_ref: "feature".into(),
                    base_ref: "main".into(),
                    base_remote: None,
                }],
                cx,
            );
        });
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(
        g2.read_with(cx, |g, cx| g.row_text_opacity(&base_update_oid, cx)),
        Some(1.0),
        "mute_base_update_merges=false persisted"
    );
}

/// `.commit-row[data-trace="dim"] { opacity: .2 }` fades a row's text and
/// chips; the lanes are the graph's own underlay in the WebView and keep
/// their lit/dim stroke. A dimmed row's lane dot is drawn at 0.2 once, not
/// 0.2 of 0.2 (parity run 2026-12-19-084345: the trace left a line nearly
/// invisible between its lit rows).
#[gpui_kit::test]
fn a_dimmed_rows_lane_dot_is_drawn_at_the_trace_dim_alpha_not_under_the_row_fade(
    cx: &mut TestAppContext,
) {
    use common::paint::{composite_at, painted_quads};
    let (fx, o) = shown(cx);
    click(cx, &fx, &row(&o.feature));
    let g = graph(cx, &fx);
    assert_eq!(
        g.read_with(cx, |g, cx| g.row_trace_state(&o.second, cx)),
        Some("dim")
    );
    assert_eq!(
        g.read_with(cx, |g, cx| g.row_trace_state(&o.init, cx)),
        Some("lit")
    );
    let (quads, scale) = painted_quads(cx, fx.handle);
    // The strongest lane mark of a row: its distance from the lane strip's
    // right edge, where nothing is drawn.
    let ink = |cx: &mut TestAppContext, oid: &str| -> f32 {
        let lanes = cx
            .update_window(fx.handle, |_, w, _| {
                w.try_find(format!("graph-lanes-{oid}")).unwrap().bounds()
            })
            .unwrap();
        let y = f32::from(lanes.center().y);
        let at = |x: f32| composite_at(&quads, scale, gpui_kit::point(x, y));
        let bg = at(f32::from(lanes.right()) - 1.);
        (0..f32::from(lanes.size.width) as usize)
            .map(|i| {
                let c = at(f32::from(lanes.left()) + i as f32 + 0.5);
                (c.r - bg.r).abs() + (c.g - bg.g).abs() + (c.b - bg.b).abs()
            })
            .fold(0., f32::max)
    };
    let (lit, dim) = (ink(cx, &o.init), ink(cx, &o.second));
    assert!(lit > 0.2, "the lit row's mark shows: {lit}");
    let ratio = dim / lit;
    assert!(
        (0.12..0.3).contains(&ratio),
        "a dimmed row's dot is 0.2 of a lit one's, not 0.04: {ratio}"
    );
}

#[gpui_kit::test]
fn lineage_tracing_lights_first_parent_chain_on_hover_and_select_and_toggles(
    cx: &mut TestAppContext,
) {
    let (fx, o) = shown(cx);
    let g = graph(cx, &fx);

    // Hovering feature lights feature + init and dims second.
    cx.update_window(fx.handle, |_, _, cx| {
        g.update(cx, |g, cx| g.set_hovered_oid(Some(o.feature.clone()), cx));
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(
        g.read_with(cx, |g, cx| g.row_trace_state(&o.feature, cx)),
        Some("lit")
    );
    assert_eq!(
        g.read_with(cx, |g, cx| g.row_trace_state(&o.init, cx)),
        Some("lit")
    );
    assert_eq!(
        g.read_with(cx, |g, cx| g.row_trace_state(&o.second, cx)),
        Some("dim")
    );

    // Clearing hover and selecting second lights second + init and dims feature.
    cx.update_window(fx.handle, |_, _, cx| {
        g.update(cx, |g, cx| g.set_hovered_oid(None, cx));
    })
    .unwrap();
    click(cx, &fx, &row(&o.second));
    assert_eq!(
        g.read_with(cx, |g, cx| g.row_trace_state(&o.second, cx)),
        Some("lit")
    );
    assert_eq!(
        g.read_with(cx, |g, cx| g.row_trace_state(&o.init, cx)),
        Some("lit")
    );
    assert_eq!(
        g.read_with(cx, |g, cx| g.row_trace_state(&o.feature, cx)),
        Some("dim")
    );

    // Toggling Trace branches off disables tracing and persists across reopen.
    right_click(cx, &fx, "graph-header");
    click(cx, &fx, "graph-toggle-branch-tracing");
    press(cx, &fx, "escape");
    assert_eq!(
        g.read_with(cx, |g, cx| g.row_trace_state(&o.second, cx)),
        None
    );
    run(cx, &fx, CommandId::GitShowGraph);
    run(cx, &fx, CommandId::GitShowGraph);
    let g2 = graph(cx, &fx);
    click(cx, &fx, &row(&o.second));
    assert_eq!(
        g2.read_with(cx, |g, cx| g.row_trace_state(&o.second, cx)),
        None
    );
}

// ── Batch GG: chip-scoped menus, scroll-anchored references, #263, #1082 ────

#[gpui_kit::test]
fn chip_scoped_and_scroll_anchored_reference_menus(cx: &mut TestAppContext) {
    let (dir, root, o) = repo();
    git(&root, &["branch", "alpha", &o.feature]);
    git(&root, &["branch", "beta", &o.feature]);
    git(&root, &["tag", "v-rel", &o.feature]);
    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);

    // Right-clicking a branch chip scopes actions strictly to that branch (PS-43c).
    right_click(cx, &fx, "graph-ref-branch-beta");
    let beta_items = texts_in(cx, &fx, "popup-menu");
    assert!(beta_items.iter().any(|t| t == "Checkout beta"));
    assert!(beta_items
        .iter()
        .any(|t| t.contains("Rename Branch 'beta'")));
    assert!(beta_items
        .iter()
        .any(|t| t.contains("Delete Branch 'beta'")));
    assert!(
        !beta_items
            .iter()
            .any(|t| t.contains("alpha") || t.contains("v-rel")),
        "chip menu must not leak sibling refs: {beta_items:?}"
    );

    // One-click backdrop right-click (#263): right-clicking another row switches directly.
    right_click(cx, &fx, &row(&o.init));
    let init_items = texts_in(cx, &fx, "popup-menu");
    assert!(
        init_items.iter().any(|t| t.contains("Delete Tag 'v1'")),
        "switched to init's menu in one click: {init_items:?}"
    );
    press(cx, &fx, "escape");

    // Right-clicking a tag chip scopes actions strictly to that tag.
    right_click(cx, &fx, "graph-ref-tag-v-rel");
    let tag_items = texts_in(cx, &fx, "popup-menu");
    assert!(tag_items.iter().any(|t| t.contains("Delete Tag 'v-rel'")));
    assert!(!tag_items.iter().any(|t| t.contains("Delete Branch")));
    press(cx, &fx, "escape");

    // `···` opens scroll-anchored References menu and transitions into scoped actions
    // inheriting the scroll anchor (#1082).
    click(cx, &fx, &format!("graph-refs-button-{}", o.feature));
    assert!(exists(cx, &fx, "popup-menu"));
    let ref_items = texts_in(cx, &fx, "popup-menu");
    assert!(ref_items.iter().any(|t| t.contains("Branch: alpha")));
    assert!(ref_items.iter().any(|t| t.contains("Branch: beta")));
    assert!(ref_items.iter().any(|t| t.contains("Tag: v-rel")));

    // Duplicate scroll notification at the exact same viewport position preserves the menu.
    let g = graph(cx, &fx);
    cx.update_window(fx.handle, |_, _, cx| {
        g.update(cx, |g, cx| g.notify_scroll_position(cx));
    })
    .unwrap();
    settle(cx, &fx);
    assert!(exists(cx, &fx, "graph-refs-item-tag-v-rel"));

    // Transition from References menu into Tag: v-rel action menu (inherits scroll anchor).
    click(cx, &fx, "graph-refs-item-tag-v-rel");
    assert!(!exists(cx, &fx, "graph-refs-item-tag-v-rel"));
    assert!(exists(cx, &fx, "popup-menu"));
    let transitioned = texts_in(cx, &fx, "popup-menu");
    assert!(transitioned
        .iter()
        .any(|t| t.contains("Delete Tag 'v-rel'")));

    // Duplicate scroll notification still preserves the transitioned menu; actual scroll closes it.
    cx.update_window(fx.handle, |_, _, cx| {
        g.update(cx, |g, cx| g.notify_scroll_position(cx));
    })
    .unwrap();
    settle(cx, &fx);
    assert!(exists(cx, &fx, "popup-menu"));

    // Create enough rows or scroll horizontally to prove real movement dismisses it (#1082).
    cx.update(|cx| {
        AppState::update_store(cx, |s| {
            s.git_graph.graph_width = Some(700.0);
            s.git_graph.show_parent = true;
        });
    });
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, _, cx| {
        g.update(cx, |g, cx| g.set_horizontal_scroll(40.0, cx));
    })
    .unwrap();
    settle(cx, &fx);
    assert!(
        !exists(cx, &fx, "popup-menu"),
        "actual horizontal scroll dismissed anchored ref menu (#1082)"
    );

    // Pressing Enter in the graph selects/opens a commit without activating files.
    let before_files = listed(cx, &fx);
    press(cx, &fx, "enter");
    assert!(selected(cx, &fx).is_some());
    assert_eq!(listed(cx, &fx), before_files);
}

// ── Batch GG: filter popover (authors, search, persistence) & merge-base ────

#[gpui_kit::test]
fn filter_popover_branch_search_authors_and_persistence(cx: &mut TestAppContext) {
    let (dir, root, o) = repo();
    git(&root, &["switch", "-q", "-c", "alice-work", &o.init]);
    fs::write(root.join("alice.txt"), "alice\n").unwrap();
    git(&root, &["add", "-A"]);
    let out = Command::new("git")
        .current_dir(&root)
        .args([
            "-c",
            "user.name=Alice",
            "-c",
            "user.email=alice@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "alice commit",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let alice_oid = rev(&root, "HEAD");

    git(&root, &["switch", "-q", "-c", "bob-work", &o.init]);
    fs::write(root.join("bob.txt"), "bob\n").unwrap();
    git(&root, &["add", "-A"]);
    let out = Command::new("git")
        .current_dir(&root)
        .args([
            "-c",
            "user.name=Bob",
            "-c",
            "user.email=bob@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "bob commit",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let bob_oid = rev(&root, "HEAD");
    git(&root, &["switch", "-q", "main"]);

    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    click(cx, &fx, "graph-filter-toggle");
    assert!(exists(cx, &fx, "graph-filter-author-Alice"));
    assert!(exists(cx, &fx, "graph-filter-author-Bob"));

    // Branch search narrows the visible branch rows.
    let g = graph(cx, &fx);
    let search = g
        .read_with(cx, |g, _| g.branch_search_input())
        .expect("branch search input");
    cx.update_window(fx.handle, |_, w, cx| {
        search.update(cx, |s, cx| s.focus(w, cx));
    })
    .unwrap();
    type_text(cx, &fx, "alice");
    assert!(exists(cx, &fx, "graph-filter-branch-alice-work"));
    assert!(!exists(cx, &fx, "graph-filter-branch-bob-work"));

    // Clear search and uncheck author Bob -> bob_oid disappears.
    keys(cx, &fx, "ctrl-a");
    press(cx, &fx, "backspace");
    click(cx, &fx, "graph-filter-author-Bob");
    let rows = row_oids(cx, &fx);
    assert!(rows.contains(&alice_oid));
    assert!(!rows.contains(&bob_oid));

    // Clicking "only" on alice-work narrows to alice-work and persists across reopen.
    click(cx, &fx, "graph-filter-only-alice-work");
    assert_eq!(row_oids(cx, &fx), [alice_oid.clone(), o.init.clone()]);
    run(cx, &fx, CommandId::GitShowGraph);
    run(cx, &fx, CommandId::GitShowGraph);
    assert_eq!(
        row_oids(cx, &fx),
        [alice_oid, o.init],
        "per-repo branch filter persisted across reopen"
    );
}

#[gpui_kit::test]
fn merge_base_jump_reveals_fork_point_across_pages_and_cancels_path_debounce_race(
    cx: &mut TestAppContext,
) {
    let (dir, root, o) = repo();
    let (_upstream, _rx) = with_origin(&root);
    git(&root, &["fetch", "-q", "origin"]);

    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    click(cx, &fx, "graph-filter-toggle");

    // Part A: pick local + remote-tracking branch refs through the actual Fork
    // Point UI pickers (exercises `branch_ref` -> `refs/heads/` & `refs/remotes/`,
    // R:gg-02) while a file-path filter is active.
    let g = graph(cx, &fx);
    click(cx, &fx, "graph-path-filter");
    type_text(cx, &fx, "f.txt");
    assert_eq!(row_oids(cx, &fx), std::slice::from_ref(&o.feature));

    click(cx, &fx, "graph-merge-first");
    assert!(exists(cx, &fx, "graph-merge-picker-1"));
    click(cx, &fx, "graph-merge-opt-1-refs/heads/feature");
    click(cx, &fx, "graph-merge-second");
    assert!(exists(cx, &fx, "graph-merge-picker-2"));
    click(cx, &fx, "graph-merge-opt-2-refs/remotes/origin/main");
    click(cx, &fx, "graph-merge-jump");
    assert_eq!(
        selected(cx, &fx).as_deref(),
        Some(o.init.as_str()),
        "merge-base of feature and origin/main is init"
    );
    assert_eq!(
        texts_in(cx, &fx, "graph-header-message"),
        ["Fork point: feature / origin/main"]
    );

    // Part B (#1281 / C:afe5cc888): typing in the path filter arms a 200ms debounce,
    // and starting jump_to_merge_base before it fires synchronously cancels the
    // pending debounce so it cannot fire mid-lookup and retire the jump.
    click(cx, &fx, "graph-filter-toggle");
    cx.update_window(fx.handle, |_, _, cx| {
        g.update(cx, |g, cx| {
            g.set_path_filter_debounce(Duration::from_millis(200));
            g.set_merge_base_latency(Duration::from_millis(300));
            g.set_merge_base_branches(
                Some("refs/heads/main".into()),
                Some("refs/heads/feature".into()),
                cx,
            );
        });
    })
    .unwrap();
    // Typing into the focused path input arms the 200ms debounce timer.
    cx.update_window(fx.handle, |_, w, cx| w.input("b.txt", cx))
        .unwrap();
    // Advance 50ms (debounce still pending, 150ms left), then start merge-base jump.
    cx.executor().advance_clock(Duration::from_millis(50));
    cx.update_window(fx.handle, |_, w, cx| {
        g.update(cx, |g, cx| g.jump_to_merge_base(w, cx));
    })
    .unwrap();
    // Advance past the 200ms debounce mark and past the 300ms lookup latency.
    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, &fx);
    assert_eq!(
        selected(cx, &fx).as_deref(),
        Some(o.init.as_str()),
        "cancelled path debounce did not retire the merge-base jump (#1281)"
    );
    assert_eq!(
        texts_in(cx, &fx, "graph-header-message"),
        ["Fork point: main / feature"]
    );

    // Part C: an external watcher reload during an in-flight merge-base lookup DOES retire it.
    click(cx, &fx, &row(&o.feature));
    assert_eq!(selected(cx, &fx).as_deref(), Some(o.feature.as_str()));
    cx.update_window(fx.handle, |_, w, cx| {
        g.update(cx, |g, cx| {
            g.set_merge_base_latency(Duration::from_millis(600));
            g.jump_to_merge_base(w, cx);
        });
    })
    .unwrap();
    // Trigger an external watcher reload while lookup is in flight.
    repo_changed(cx, &fx);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    assert_eq!(
        selected(cx, &fx).as_deref(),
        Some(o.feature.as_str()),
        "external reload retired stale merge-base jump without hijacking selection"
    );
}

// ── Batch GG: snapshot cache remount (#505) & F5 local-branch sync (#1590) ──

#[gpui_kit::test]
fn snapshot_cache_hydrates_on_remount_paginates_and_evicts_on_watcher_or_f5(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["config", "user.name", "t"]);
    git(&root, &["config", "user.email", "t@t"]);
    let total = 750;
    let mut stream = String::new();
    for i in 0..total {
        let msg = format!("c{i}");
        stream.push_str(&format!(
            "commit refs/heads/main\nmark :{}\ncommitter t <t@t> {} +0000\ndata {}\n{}\n",
            i + 1,
            T0 + i as i64,
            msg.len(),
            msg
        ));
        if i > 0 {
            stream.push_str(&format!("from :{i}\n"));
        }
        stream.push('\n');
    }
    let mut child = Command::new("git")
        .current_dir(&root)
        .args(["fast-import", "--quiet"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write as _;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stream.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
    git(&root, &["reset", "-q", "--hard", "main"]);

    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    let loads_initial = cx.update(|cx| AppState::get(cx).git_graph_cache.log_loads);
    assert_eq!(loads_initial, 1);

    // Close and reopen: frame 0 hydrates synchronously from the snapshot cache
    // (no loading placeholder, rows immediately present) and, with nothing
    // changed since, starts no history read (#505, L:505).
    run(cx, &fx, CommandId::GitShowGraph);
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(!exists(cx, &fx, "graph-loading"));
    let g_remounted = graph(cx, &fx);
    assert!(
        g_remounted.read_with(cx, |g, _| g.hydrated_from_cache()),
        "remount hydrated synchronously from GraphSnapshotCache (#505)"
    );
    let loads_after_remount = cx.update(|cx| AppState::get(cx).git_graph_cache.log_loads);
    assert_eq!(
        loads_after_remount, loads_initial,
        "a valid cached remount skips the reload (L:505)"
    );

    // Cached partial history still paginates all the way to the oldest commit.
    for _ in 0..10 {
        press(cx, &fx, "end");
    }
    assert_eq!(row_oids(cx, &fx).len(), total);

    // Pressing F5 evicts the cache and reloads fresh history.
    let f5_commit = commit(&fx.root, "f5.txt", "from f5\n", "f5 commit", T0 + 9_000);
    press(cx, &fx, "f5");
    let loads_after_f5 = cx.update(|cx| AppState::get(cx).git_graph_cache.log_loads);
    assert!(
        loads_after_f5 > loads_after_remount,
        "F5 evicted cache and reloaded history"
    );
    assert_eq!(row_oids(cx, &fx)[0], f5_commit);

    // An external commit delivered via the repository watcher also evicts and reloads.
    let fresh = commit(&fx.root, "fresh.txt", "new\n", "fresh", T0 + 10_000);
    repo_changed(cx, &fx);
    let loads_after_watch = cx.update(|cx| AppState::get(cx).git_graph_cache.log_loads);
    assert!(loads_after_watch > loads_after_f5);
    assert_eq!(row_oids(cx, &fx)[0], fresh);
}

#[gpui_kit::test]
fn f5_local_branch_sync_fast_forwards_reports_diverged_and_protects_linked_worktree(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let base = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let origin = base.join("origin.git");
    git(&base, &["init", "-q", "--bare", origin.to_str().unwrap()]);
    let root = base.join("work");
    git(
        &base,
        &[
            "clone",
            "-q",
            origin.to_str().unwrap(),
            root.to_str().unwrap(),
        ],
    );
    git(&root, &["config", "user.name", "t"]);
    git(&root, &["config", "user.email", "t@t"]);
    git(&root, &["checkout", "-q", "-b", "main"]);
    let init = commit(&root, "a.txt", "a\n", "init", T0);
    git(&root, &["push", "-q", "-u", "origin", "main"]);

    // Three tracking branches: behind-free, diverged-b, and wt-branch (checked out in linked worktree).
    for b in ["behind-free", "diverged-b", "wt-branch"] {
        git(&root, &["branch", b, &init]);
        git(&root, &["push", "-q", "-u", "origin", b]);
    }
    let linked_wt = base.join("linked-wt");
    git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            linked_wt.to_str().unwrap(),
            "wt-branch",
        ],
    );
    // Advance all three branches on origin from a second clone.
    let other = base.join("other");
    git(
        &base,
        &[
            "clone",
            "-q",
            origin.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    git(&other, &["config", "user.name", "t"]);
    git(&other, &["config", "user.email", "t@t"]);
    let mut remote_tips = std::collections::HashMap::new();
    for b in ["behind-free", "diverged-b", "wt-branch"] {
        git(&other, &["checkout", "-q", "-B", b, &format!("origin/{b}")]);
        let tip = commit(
            &other,
            &format!("{b}.txt"),
            "remote\n",
            &format!("remote {b}"),
            T0 + 400,
        );
        git(&other, &["push", "-q", "origin", b]);
        remote_tips.insert(b.to_string(), tip);
    }
    // Make local diverged-b diverge with its own local commit.
    git(&root, &["checkout", "-q", "diverged-b"]);
    let local_diverged = commit(&root, "div.txt", "local\n", "local diverge", T0 + 450);
    git(&root, &["checkout", "-q", "main"]);

    let fx = open(cx, dir, root);
    let toasts = record_toasts(cx, &fx);
    run(cx, &fx, CommandId::GitShowGraph);
    run(cx, &fx, CommandId::ToggleF5SyncsLocalBranches);
    press(cx, &fx, "f5");

    assert_eq!(
        rev(&fx.root, "behind-free"),
        remote_tips["behind-free"],
        "free behind branch fast-forwarded"
    );
    assert_eq!(
        rev(&fx.root, "wt-branch"),
        init,
        "branch checked out in linked worktree MUST NOT be moved (#1590)"
    );
    assert_eq!(
        rev(&fx.root, "diverged-b"),
        local_diverged,
        "diverged branch left intact"
    );
    assert!(
        has_toast(
            &toasts,
            ToastKind::Error,
            "Diverged (not synced): diverged-b"
        ),
        "diverged toast missing: {:?}",
        toasts.borrow()
    );
    assert!(
        has_toast(&toasts, ToastKind::Success, "Fast-forwarded 1 branch"),
        "fast-forward toast missing: {:?}",
        toasts.borrow()
    );
}

// ── Batch GG: branch-line jump edges, undo coverage, layout invariants ──────

#[gpui_kit::test]
fn branch_line_jump_skips_stashes_noops_at_ends_and_keeps_file_selection(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    // Create a stash on HEAD and an uncommitted modification.
    fs::write(fx.root.join("a.txt"), "stashed\n").unwrap();
    git(&fx.root, &["stash", "push", "-q", "-m", "wip stash"]);
    fs::write(fx.root.join("b.txt"), "dirty\n").unwrap();
    repo_changed(cx, &fx);

    let files_before = listed(cx, &fx);
    // From HEAD (o.second), Ctrl+Up skips the woven stash row and lands on Uncommitted Changes.
    click(cx, &fx, &row(&o.second));
    keys(cx, &fx, "ctrl-up");
    assert_eq!(
        selected(cx, &fx).as_deref(),
        Some(explorer_gpui::domain::git_graph::UNCOMMITTED_OID)
    );

    // Palette command Select Older Commit on Branch Line steps back to HEAD (o.second).
    run(cx, &fx, CommandId::GitGraphSelectOlderOnLine);
    assert_eq!(selected(cx, &fx).as_deref(), Some(o.second.as_str()));

    // Stepping down to init and pressing Ctrl+Down at root is a no-op.
    run(cx, &fx, CommandId::GitGraphSelectOlderOnLine);
    assert_eq!(selected(cx, &fx).as_deref(), Some(o.init.as_str()));
    keys(cx, &fx, "ctrl-down");
    assert_eq!(selected(cx, &fx).as_deref(), Some(o.init.as_str()));

    // Palette command Select Newer Commit on Branch Line steps forward again.
    run(cx, &fx, CommandId::GitGraphSelectNewerOnLine);
    assert_eq!(selected(cx, &fx).as_deref(), Some(o.second.as_str()));
    assert_eq!(listed(cx, &fx), files_before);
}

#[gpui_kit::test]
fn undo_covers_branch_rename_stays_repo_scoped_and_keeps_file_undo_outside_graph(
    cx: &mut TestAppContext,
) {
    let (fx, o) = shown(cx);
    // Rename branch -> undo restores old name.
    menu(cx, &fx, &o.feature, M_RENAME);
    answer_prompt(cx, &fx, "renamed-topic");
    assert!(ref_exists(&fx.root, "refs/heads/renamed-topic"));
    assert!(!ref_exists(&fx.root, "refs/heads/feature"));
    keys(cx, &fx, "ctrl-z");
    assert!(exists(cx, &fx, "graph-undo-confirm"));
    click(cx, &fx, "graph-undo-confirm");
    assert!(ref_exists(&fx.root, "refs/heads/feature"));
    assert!(!ref_exists(&fx.root, "refs/heads/renamed-topic"));

    // Record another undoable op on repo 1, then navigate to a separate repo 2:
    // repo 2 must NOT see repo 1's undo receipt.
    menu(cx, &fx, &o.feature, M_RENAME);
    answer_prompt(cx, &fx, "still-repo1");
    let (_dir2, root2, _) = repo();
    let toasts = record_toasts(cx, &fx);
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    cx.update_window(fx.handle, |_, _, cx| {
        pane.update(cx, |p, cx| p.navigate(&s(&root2), cx));
    })
    .unwrap();
    settle(cx, &fx);
    let g2 = graph(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| {
        g2.update(cx, |g, cx| g.focus(w, cx));
    })
    .unwrap();
    settle(cx, &fx);
    keys(cx, &fx, "ctrl-z");
    assert!(!exists(cx, &fx, "graph-undo-confirm"));
    assert!(has_toast(
        &toasts,
        ToastKind::Info,
        "Nothing to undo in this git graph"
    ));

    // Closing the graph leaves Ctrl+Z to the file explorer (no graph undo modal).
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(!exists(cx, &fx, "git-graph"));
    keys(cx, &fx, "ctrl-z");
    assert!(!exists(cx, &fx, "graph-undo-confirm"));
}

#[gpui_kit::test]
fn git_graph_layout_invariants_are_clean(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    let s1 = collect_graph_surface(cx, &fx, "git graph default");
    common::layout::assert_clean(&s1, "git graph default");

    click(cx, &fx, &row(&o.feature));
    let s2 = collect_graph_surface(cx, &fx, "git graph with inline detail");
    common::layout::assert_clean(&s2, "git graph with inline detail");

    click(cx, &fx, "graph-filter-toggle");
    let s3 = collect_graph_surface(cx, &fx, "git graph with filter popover");
    common::layout::assert_clean(&s3, "git graph with filter popover");
}

// ── Review regression suite (cache staleness, trace perf, paging, keyboard scroll) ──

#[gpui_kit::test]
fn reopening_a_hidden_graph_includes_external_and_scm_commits(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);

    // 1. Hide the graph, make a real external git commit and let the
    //    repository watch report it while no graph is shown: the cache's own
    //    watch lease evicts the snapshot (git-cache-lifetime), so reopening
    //    shows the new commit.
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(!exists(cx, &fx, "git-graph"));
    assert!(cx.update(|cx| !AppState::get(cx).git_graph_cache.is_empty()));
    let external_oid = commit(
        &fx.root,
        "external.txt",
        "from outside\n",
        "external while hidden",
        T0 + 500,
    );
    repo_changed(cx, &fx);
    assert!(
        cx.update(|cx| AppState::get(cx).git_graph_cache.is_empty()),
        "the hidden graph's lease evicted its snapshot"
    );
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(exists(cx, &fx, "git-graph"));
    assert_eq!(
        row_oids(cx, &fx)[0],
        external_oid,
        "reopening a hidden graph must include an external commit made while hidden"
    );

    // 2. Hide the graph, enable Git Status Indicators & SCM panel, stage and
    //    commit via the SCM panel, then verify the cache was evicted and
    //    reopening shows the SCM commit.
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(!exists(cx, &fx, "git-graph"));
    fs::write(fx.root.join("scm-hidden.txt"), "via scm\n").unwrap();
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_git_status = true));
    run(cx, &fx, CommandId::ToggleScmPanel);
    assert!(exists(cx, &fx, "scm-panel"));
    let scm = fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).scm_panel(cx))
        .expect("scm panel open");
    click(cx, &fx, "scm-stage-untracked-scm-hidden.txt");
    let msg = scm.read_with(cx, |s, _| s.message_input().clone());
    cx.update_window(fx.handle, |_, w, cx| {
        msg.update(cx, |m, cx| m.set_value("scm while hidden", w, cx));
        scm.update(cx, |s, cx| s.commit(false, cx));
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(subject(&fx.root, "HEAD"), "scm while hidden");
    let scm_oid = rev(&fx.root, "HEAD");
    // Cache must have been evicted by the SCM commit.
    assert!(
        cx.update(|cx| AppState::get(cx).git_graph_cache.is_empty()),
        "SCM commit must evict GraphSnapshotCache for the repository"
    );

    run(cx, &fx, CommandId::GitShowGraph);
    assert_eq!(
        row_oids(cx, &fx)[0],
        scm_oid,
        "reopening a hidden graph includes an SCM commit made while hidden"
    );
}

#[gpui_kit::test]
fn lineage_trace_is_computed_once_per_selection_change_across_many_rows(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["config", "user.name", "t"]);
    git(&root, &["config", "user.email", "t@t"]);
    let total = 60;
    let mut stream = String::new();
    for i in 0..total {
        let msg = format!("c{i}");
        stream.push_str(&format!(
            "commit refs/heads/main\nmark :{}\ncommitter t <t@t> {} +0000\ndata {}\n{}\n",
            i + 1,
            T0 + i as i64,
            msg.len(),
            msg
        ));
        if i > 0 {
            stream.push_str(&format!("from :{i}\n"));
        }
        stream.push('\n');
    }
    let mut child = Command::new("git")
        .current_dir(&root)
        .args(["fast-import", "--quiet"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write as _;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stream.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
    git(&root, &["reset", "-q", "--hard", "main"]);

    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    let g = graph(cx, &fx);
    assert_eq!(
        g.read_with(cx, |g, _| g.trace_computations()),
        0,
        "no trace computed when nothing is hovered or selected"
    );

    // Selecting row 0 computes the trace ONCE across all visible rows (not once per row!).
    let rows = row_oids(cx, &fx);
    click(cx, &fx, &row(&rows[0]));
    let after_select = g.read_with(cx, |g, _| g.trace_computations());
    assert_eq!(
        after_select, 1,
        "trace must be computed once for selection across all visible rows"
    );

    // Forcing 5 redundant re-renders without changing hover/selection computes 0 more times.
    for _ in 0..5 {
        cx.update_window(fx.handle, |_, _, cx| {
            g.update(cx, |_, cx| cx.notify());
        })
        .unwrap();
        settle(cx, &fx);
    }
    assert_eq!(
        g.read_with(cx, |g, _| g.trace_computations()),
        1,
        "re-rendering without hover/selection change must reuse cached trace"
    );

    // Hovering a different row recomputes exactly once.
    cx.update_window(fx.handle, |_, _, cx| {
        g.update(cx, |g, cx| g.set_hovered_oid(Some(rows[5].clone()), cx));
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(
        g.read_with(cx, |g, _| g.trace_computations()),
        2,
        "changing hover computes trace once (not once per visible row)"
    );
}

#[gpui_kit::test]
fn merge_base_jump_pages_through_700_commits_to_reveal_fork_point(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["config", "user.name", "t"]);
    git(&root, &["config", "user.email", "t@t"]);
    // 700 commits on main; `feature` forks from mark :11 (c10, well past page 1 = 300).
    let total = 700;
    let mut stream = String::new();
    for i in 0..total {
        let msg = format!("c{i}");
        stream.push_str(&format!(
            "commit refs/heads/main\nmark :{}\ncommitter t <t@t> {} +0000\ndata {}\n{}\n",
            i + 1,
            T0 + i as i64,
            msg.len(),
            msg
        ));
        if i > 0 {
            stream.push_str(&format!("from :{i}\n"));
        }
        stream.push('\n');
    }
    let feat_msg = "feature tip";
    stream.push_str(&format!(
        "commit refs/heads/feature\nmark :999\ncommitter t <t@t> {} +0000\ndata {}\n{}\nfrom :11\n\n",
        T0 + total as i64 + 10,
        feat_msg.len(),
        feat_msg
    ));
    let mut child = Command::new("git")
        .current_dir(&root)
        .args(["fast-import", "--quiet"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write as _;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stream.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
    git(&root, &["reset", "-q", "--hard", "main"]);
    let fork_oid = rev(&root, "feature~1");

    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    let initial_rows = row_oids(cx, &fx);
    assert!(
        initial_rows.len() < total,
        "first page is partial ({})",
        initial_rows.len()
    );
    assert!(
        !initial_rows.contains(&fork_oid),
        "fork point c10 must start beyond page 1"
    );

    // Pick both branches via the real UI picker buttons and click Jump to merge-base.
    click(cx, &fx, "graph-filter-toggle");
    click(cx, &fx, "graph-merge-first");
    click(cx, &fx, "graph-merge-opt-1-refs/heads/main");
    click(cx, &fx, "graph-merge-second");
    click(cx, &fx, "graph-merge-opt-2-refs/heads/feature");
    click(cx, &fx, "graph-merge-jump");

    assert!(
        row_oids(cx, &fx).contains(&fork_oid),
        "merge-base jump paged through history to load c10"
    );
    assert_eq!(
        selected(cx, &fx).as_deref(),
        Some(fork_oid.as_str()),
        "fork point c10 is selected after paging"
    );
    assert_eq!(
        texts_in(cx, &fx, "graph-header-message"),
        ["Fork point: main / feature"]
    );
}

/// A repository with `total` linear commits on main, checked out.
fn linear_repo(total: usize) -> (tempfile::TempDir, PathBuf, String) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["config", "user.name", "t"]);
    git(&root, &["config", "user.email", "t@t"]);
    let mut stream = String::new();
    for i in 0..total {
        let msg = format!("k{i}");
        stream.push_str(&format!(
            "commit refs/heads/main\nmark :{}\ncommitter t <t@t> {} +0000\ndata {}\n{}\n",
            i + 1,
            T0 + i as i64,
            msg.len(),
            msg
        ));
        if i > 0 {
            stream.push_str(&format!("from :{i}\n"));
        }
        stream.push('\n');
    }
    let mut child = Command::new("git")
        .current_dir(&root)
        .args(["fast-import", "--quiet"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write as _;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stream.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
    git(&root, &["reset", "-q", "--hard", "main"]);
    let head = rev(&root, "HEAD");
    (dir, root, head)
}

#[gpui_kit::test]
fn keyboard_scrolling_dismisses_scroll_anchored_reference_menu(cx: &mut TestAppContext) {
    let (dir, root, head) = linear_repo(50);

    let fx = open_sized(cx, dir, root, 1200., 500.);
    run(cx, &fx, CommandId::GitShowGraph);

    // Open the scroll-anchored `···` References menu on HEAD, then press PageDown
    // enough times to scroll the viewport: the anchored menu must dismiss.
    click(cx, &fx, &format!("graph-refs-button-{head}"));
    assert!(exists(cx, &fx, "popup-menu"));
    for _ in 0..3 {
        press(cx, &fx, "pagedown");
    }
    assert!(
        !exists(cx, &fx, "popup-menu"),
        "PageDown keyboard scrolling must dismiss scroll-anchored references menu"
    );

    // Return to top, re-open `···`, and press End: must dismiss immediately on
    // the very first frame (no 1-frame stale anchored menu flash).
    press(cx, &fx, "home");
    click(cx, &fx, &format!("graph-refs-button-{head}"));
    assert!(exists(cx, &fx, "popup-menu"));
    cx.update_window(fx.handle, |_, w, cx| w.press("end", cx))
        .unwrap();
    common::settle(cx, fx.handle, 1);
    assert!(
        !exists(cx, &fx, "popup-menu"),
        "End keyboard scrolling must dismiss scroll-anchored references menu on frame 1"
    );
}

/// KIT-B-R11 review: the references menu holds back the window's tooltips
/// exactly while it is open. The render-time scroll-anchored dismissal
/// (the viewport moved without a scroll event: here GPUI clamps the
/// horizontal scroll when a wider window leaves nothing to scroll) closes
/// it inside a render; a guard synced at the top of that render outlived
/// the menu until a later one.
#[gpui_kit::test]
fn a_scroll_dismissed_menu_stops_holding_back_tooltips_at_once(cx: &mut TestAppContext) {
    let (dir, root, head) = linear_repo(5);
    let fx = open_sized(cx, dir, root, 900., 500.);
    run(cx, &fx, CommandId::GitShowGraph);
    cx.update(|cx| {
        AppState::update_store(cx, |s| {
            s.git_graph.graph_width = Some(400.0);
            s.git_graph.show_parent = true;
        });
    });
    settle(cx, &fx);
    let g = graph(cx, &fx);
    cx.update_window(fx.handle, |_, _, cx| {
        g.update(cx, |g, cx| g.set_horizontal_scroll(40.0, cx));
    })
    .unwrap();
    settle(cx, &fx);
    assert!(g.read_with(cx, |g, _| g.horizontal_scroll_left()) > 0.);
    let holds = |cx: &mut TestAppContext| {
        cx.update_window(fx.handle, |_, w, cx| {
            explorer_gpui::ui::tooltip::menu_holds(w, cx)
        })
        .unwrap()
    };
    assert!(!holds(cx));
    click(cx, &fx, &format!("graph-refs-button-{head}"));
    assert!(exists(cx, &fx, "popup-menu"));
    assert!(holds(cx), "the open menu holds tooltips back");
    gpui_kit::VisualTestContext::from_window(fx.handle, cx)
        .simulate_resize(gpui_kit::size(px(2400.), px(500.)));
    let mut dismissed = false;
    for _ in 0..8 {
        if !exists(cx, &fx, "popup-menu") {
            assert!(!holds(cx), "its hold ends with it, in the same frame");
            dismissed = true;
            break;
        }
        cx.run_until_parked();
        cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
            .unwrap();
    }
    assert!(dismissed, "the moved viewport dismissed the anchored menu");
}

// ── Batch GG3: pixel residuals ──────────────────────────────────────────────

/// A quad painted inside element `id`, in window pixels.
#[derive(Debug, Clone, Copy)]
struct PaintedMark {
    bounds: Bounds<f32>,
    fill: Option<gpui_kit::Hsla>,
    border: gpui_kit::Hsla,
    ring: f32,
}

fn quads_inside(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Vec<PaintedMark> {
    let area = common::paint::f32_bounds(bounds_of(cx, fx, id));
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    quads
        .iter()
        .map(|q| PaintedMark {
            bounds: Bounds::new(
                gpui_kit::point(q.bounds.origin.x.0 / scale, q.bounds.origin.y.0 / scale),
                size(
                    q.bounds.size.width.0 / scale,
                    q.bounds.size.height.0 / scale,
                ),
            ),
            fill: q.background.as_solid().filter(|c| !c.is_transparent()),
            border: q.border_color,
            ring: q.border_widths.left.0 / scale,
        })
        .filter(|m| {
            m.bounds.origin.x >= area.origin.x - 0.5
                && m.bounds.origin.y >= area.origin.y - 0.5
                && m.bounds.right() <= area.right() + 0.5
                && m.bounds.bottom() <= area.bottom() + 0.5
        })
        .collect()
}

fn hex(rgb: u32) -> gpui_kit::Hsla {
    gpui_kit::rgb(rgb).into()
}

/// GG3-7 / GG3-9 (`GitGraphLanes.svelte`): the Uncommitted Changes dot is
/// an open circle in the card colour with a 2px `#808080` ring (r=4 plus
/// half the stroke: 10px across), not a lane-coloured ring; a stash is a
/// 2px lane-coloured ring (r=4.5, unfilled) around an r=2 dot, not a
/// rounded square.
#[gpui_kit::test]
fn uncommitted_and_stash_marks_follow_the_lane_svg(cx: &mut TestAppContext) {
    let (dir, root, _) = repo();
    fs::write(root.join("a.txt"), "stashed\n").unwrap();
    git(&root, &["stash", "-q"]);
    let stash = rev(&root, "stash@{0}");
    fs::write(root.join("a.txt"), "dirty\n").unwrap();
    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    assert_eq!(row_oids(cx, &fx)[0], "*");
    let card = cx.read(|cx| explorer_gpui::ui::theme::Tokens::get(cx).c(|t| t.card));

    let marks = quads_inside(cx, &fx, "graph-lanes-*");
    let open_circle = marks
        .iter()
        .find(|m| common::paint::same(m.border, hex(0x808080)))
        .unwrap_or_else(|| panic!("a grey ring on the uncommitted row: {marks:?}"));
    assert!(
        open_circle
            .fill
            .is_some_and(|f| common::paint::same(f, card)),
        "filled with --background-card: {open_circle:?}"
    );
    assert!((open_circle.ring - 2.).abs() < 0.01, "{open_circle:?}");
    assert!(
        (open_circle.bounds.size.width - 10.).abs() < 0.6,
        "r=4 plus half its 2px stroke: {open_circle:?}"
    );

    let marks = quads_inside(cx, &fx, &format!("graph-lanes-{stash}"));
    let ring = marks
        .iter()
        .find(|m| m.fill.is_none() && m.ring > 1.)
        .unwrap_or_else(|| panic!("an unfilled ring on the stash row: {marks:?}"));
    assert!(
        (ring.bounds.size.width - 11.).abs() < 0.6,
        "r=4.5 plus half its stroke: {ring:?}"
    );
    let centre = marks
        .iter()
        .find(|m| m.fill.is_some_and(|f| common::paint::same(f, ring.border)))
        .unwrap_or_else(|| panic!("a dot in the ring's colour: {marks:?}"));
    assert!(
        (centre.bounds.size.width - 4.).abs() < 0.6,
        "r=2: {centre:?}"
    );
    assert!(
        (centre.bounds.center().x - ring.bounds.center().x).abs() < 0.5
            && (centre.bounds.center().y - ring.bounds.center().y).abs() < 0.5,
        "concentric"
    );
}

/// A working tree with one staged file (`c.txt`), two changed (`a.txt`,
/// `b.txt`) and one untracked (`new.txt`), its inline commit panel open.
fn commit_panel(cx: &mut TestAppContext) -> (Fixture, Entity<GitGraphView>) {
    let (fx, _) = shown(cx);
    fs::write(fx.root.join("a.txt"), "a\nchanged\n").unwrap();
    fs::write(fx.root.join("b.txt"), "b\nchanged\n").unwrap();
    fs::write(fx.root.join("c.txt"), "staged\n").unwrap();
    git(&fx.root, &["add", "c.txt"]);
    fs::write(fx.root.join("new.txt"), "untracked\n").unwrap();
    repo_changed(cx, &fx);
    click(
        cx,
        &fx,
        &row(explorer_gpui::domain::git_graph::UNCOMMITTED_OID),
    );
    assert!(exists(cx, &fx, "graph-commit-box"));
    // The list measures the expanded row's new height on the next frame.
    settle(cx, &fx);
    let g = graph(cx, &fx);
    (fx, g)
}

fn snapshot(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> (bool, Option<bool>) {
    let id = id.to_string();
    cx.update_window(fx.handle, |_, w, _| {
        w.try_find(id).map(|e| (e.visible(), e.disabled()))
    })
    .unwrap()
    .expect("element painted")
}

/// The topmost solid colour painted at `p`.
fn paint_at(cx: &mut TestAppContext, fx: &Fixture, p: Point<f32>) -> Option<gpui_kit::Hsla> {
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    match common::paint::top_paint(&quads, scale, p) {
        Some(common::paint::Paint::Solid(c)) => Some(c),
        _ => None,
    }
}

fn drag_y(cx: &mut TestAppContext, fx: &Fixture, id: &str, dy: f32) {
    let from = bounds_of(cx, fx, id).center();
    let to = Point::new(from.x, from.y + px(dy));
    cx.update_window(fx.handle, |_, w, cx| w.drag(from, to, cx))
        .unwrap();
    settle(cx, fx);
}

/// GG3-1, GG3-2, GG3-3, GG3-6 (`GitGraphCommitDetail.svelte`,
/// `GitGraphView.svelte` `.commit-detail-inline`): group heads read
/// uppercase; file rows are one 21px body line plus 2px padding, 3px
/// apart, groups 8px apart; the panel is the window background in a
/// divider border; the message box is the textarea's two rows (48px) in
/// the window background with a corner grip that resizes it, never under
/// 44px; an empty message dims Commit to half and marks it disabled.
#[gpui_kit::test]
fn inline_commit_panel_follows_the_webview_css(cx: &mut TestAppContext) {
    let (fx, g) = commit_panel(cx);
    for (section, label) in [
        ("staged", "STAGED CHANGES"),
        ("changes", "CHANGES"),
        ("untracked", "UNTRACKED"),
    ] {
        assert_eq!(
            texts_in(cx, &fx, &format!("graph-stage-label-{section}")),
            [label]
        );
    }

    // Rows: 25px, plus a root file's 5.4px letter drop
    // (`a_root_files_status_letter_drops_below_its_name`), 3px apart.
    let a = bounds_of(cx, &fx, "graph-file-a.txt");
    let b = bounds_of(cx, &fx, "graph-file-b.txt");
    assert!((a.size.height - px(30.4)).abs() < px(0.6), "{a:?}");
    assert!(
        (b.top() - a.top() - a.size.height - px(3.)).abs() < px(0.6),
        "rows 3px apart: {a:?} {b:?}"
    );
    // Groups: 8px below the last row; heads 2px around the Stage all
    // button's 16.5px caption line and 1px border (22.5px).
    let staged = bounds_of(cx, &fx, "graph-stage-group-staged");
    let changes = bounds_of(cx, &fx, "graph-stage-group-changes");
    assert!(
        (changes.top() - staged.bottom() - px(8.)).abs() < px(0.6),
        "{staged:?} {changes:?}"
    );
    let head = bounds_of(cx, &fx, "graph-stage-head-changes");
    assert!(
        head.size.height >= px(22.) && head.size.height <= px(23.),
        "{head:?}"
    );
    assert!(
        (a.top() - head.bottom()).abs() < px(0.6),
        "rows follow the head"
    );

    // The panel: window background inside a divider border.
    let (background, divider) = cx.read(|cx| {
        let tk = explorer_gpui::ui::theme::Tokens::get(cx);
        (tk.c(|t| t.background), tk.c(|t| t.divider))
    });
    let panel = common::paint::f32_bounds(bounds_of(cx, &fx, "graph-detail"));
    let inside = Point::new(panel.origin.x + 12., panel.origin.y + 5.);
    let fill = paint_at(cx, &fx, inside).expect("the panel paints");
    assert!(common::paint::same(fill, background), "fill {fill:?}");
    let edge = Point::new(panel.origin.x + 40., panel.origin.y + 0.5);
    let border = paint_at(cx, &fx, edge).expect("the border paints");
    assert!(common::paint::same(border, divider), "border {border:?}");

    // The message box.
    let message = bounds_of(cx, &fx, "graph-commit-message");
    assert!(
        (message.size.height - px(48.)).abs() < px(0.6),
        "{message:?}"
    );
    let m = common::paint::f32_bounds(message);
    let box_fill = paint_at(cx, &fx, Point::new(m.origin.x + 3., m.center().y)).unwrap();
    assert!(common::paint::same(box_fill, background), "{box_fill:?}");
    // PIX-1213b: the empty box's placeholder starts on the first row, inside
    // the 1px border and 6px 8px padding (parity `git-graph-uncommitted`,
    // run 2026-12-13-093229: its glyphs 12px under the border at 140%,
    // GPUI's 21px, centred).
    let input = g
        .read_with(cx, |g, _| g.commit_message_input())
        .expect("commit textarea");
    let row = cx.read(|cx| input.read(cx).row_bounds(0).expect("the placeholder row"));
    assert!(
        (row.top() - message.top() - px(7.)).abs() < px(0.6),
        "the placeholder's row starts at the top padding: {row:?} in {message:?}"
    );
    assert!(
        (row.size.height - px(17.)).abs() < px(0.6),
        "Inter 14px's normal 17px line: {row:?}"
    );
    let grip = bounds_of(cx, &fx, "graph-commit-grip");
    assert!(
        grip.right() <= message.right() && grip.bottom() <= message.bottom(),
        "the grip sits in the box's corner: {grip:?} in {message:?}"
    );
    drag_y(cx, &fx, "graph-commit-grip", 40.);
    assert!((g.read_with(cx, |g, cx| g.commit_box_height(cx)) - 88.).abs() < 1.);
    let grown = bounds_of(cx, &fx, "graph-commit-message");
    assert!((grown.size.height - px(88.)).abs() < px(1.), "{grown:?}");
    let a_after = bounds_of(cx, &fx, "graph-file-a.txt");
    assert!(a_after.top() >= a.top(), "the files keep their place");
    // TXT-R4: WebKit keeps a dragged textarea at least as tall as it was
    // when first dragged (`minimumSizeForResizing`): its `rows="2"` 48px,
    // above the 44px `min-height`; WebView2's Chromium stops at that.
    drag_y(cx, &fx, "graph-commit-grip", -300.);
    assert_eq!(
        g.read_with(cx, |g, cx| g.commit_box_height(cx)),
        if cfg!(windows) { 44. } else { 48. },
        "clamped"
    );

    // Commit (1) with an empty message: disabled, at half opacity.
    assert_eq!(
        g.read_with(cx, |g, _| g.commit_button_label()),
        "Commit (1)"
    );
    assert_eq!(snapshot(cx, &fx, "graph-commit-btn").1, Some(true));
    // PIX-3(e): `.commit-box-btn:disabled { opacity: .5 }` fades the button
    // as one group: fill and label are each half themselves over the panel
    // (the WebView's label (134,136,139) under aurora). GPUI's per-paint
    // opacity faded the white label over the faded fill, (154,189,187).
    let (accent, panel_fill) = cx.read(|cx| {
        let tk = explorer_gpui::ui::theme::Tokens::get(cx);
        (tk.c(|t| t.accent), tk.c(|t| t.background))
    });
    let half = |c: gpui_kit::Hsla| panel_fill.blend(c.opacity(0.5));
    let btn = common::paint::f32_bounds(bounds_of(cx, &fx, "graph-commit-btn"));
    let dimmed = paint_at(cx, &fx, Point::new(btn.origin.x + 3., btn.center().y)).unwrap();
    assert!(
        common::paint::same(dimmed, half(accent)),
        "dimmed: {dimmed:?}"
    );
    let label = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|t| t.text() == "Commit (1)")
                .map(|t| t.color())
        })
        .unwrap()
        .expect("the Commit label");
    assert!(
        common::paint::same(label, half(gpui_kit::white())),
        "the label is half white over the panel, once: {label:?}"
    );
    let input = g
        .read_with(cx, |g, _| g.commit_message_input())
        .expect("commit textarea");
    cx.update_window(fx.handle, |_, w, cx| {
        input.update(cx, |s, cx| s.set_value("feat: ready", w, cx));
    })
    .unwrap();
    settle(cx, &fx);
    assert_ne!(snapshot(cx, &fx, "graph-commit-btn").1, Some(true));
    let lit = paint_at(cx, &fx, Point::new(btn.origin.x + 3., btn.center().y)).unwrap();
    assert!(common::paint::same(lit, accent), "enabled: {lit:?}");

    for zoom in [100, 140] {
        set_zoom(cx, &fx, zoom);
        let name = format!("inline commit panel at {zoom}%");
        let surface = collect_graph_surface(cx, &fx, &name);
        common::layout::assert_clean(&surface, &name);
    }
}

/// `canCommit`: unresolved conflicts keep Commit disabled even with a
/// message and staged files.
#[gpui_kit::test]
fn a_conflict_keeps_the_inline_commit_disabled(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    // Conflict a.txt between main and a side branch.
    git(&fx.root, &["switch", "-q", "-c", "side"]);
    commit(&fx.root, "a.txt", "side\n", "side", T0 + 400);
    git(&fx.root, &["switch", "-q", "main"]);
    commit(&fx.root, "a.txt", "main\n", "main", T0 + 500);
    let _ = Command::new("git")
        .args(["merge", "-q", "side"])
        .current_dir(&fx.root)
        .output()
        .unwrap();
    fs::write(fx.root.join("c.txt"), "staged\n").unwrap();
    git(&fx.root, &["add", "c.txt"]);
    repo_changed(cx, &fx);
    click(
        cx,
        &fx,
        &row(explorer_gpui::domain::git_graph::UNCOMMITTED_OID),
    );
    let g = graph(cx, &fx);
    let input = g
        .read_with(cx, |g, _| g.commit_message_input())
        .expect("commit textarea");
    cx.update_window(fx.handle, |_, w, cx| {
        input.update(cx, |s, cx| s.set_value("merge", w, cx));
    })
    .unwrap();
    settle(cx, &fx);
    assert!(
        exists(cx, &fx, "graph-stage-group-merge"),
        "a conflict listed"
    );
    assert!(!g.read_with(cx, |g, cx| g.commit_enabled(cx)));
    assert_eq!(snapshot(cx, &fx, "graph-commit-btn").1, Some(true));
}

/// GG3-4 (`.detail-close`): the inline detail's close (x) sits 8px from its
/// top and 10px from its right, and closes it like Escape, on a commit and
/// on the uncommitted panel.
#[gpui_kit::test]
fn the_inline_detail_close_button_closes_it(cx: &mut TestAppContext) {
    let (fx, _) = commit_panel(cx);
    let second = rev(&fx.root, "HEAD");
    let panel = bounds_of(cx, &fx, "graph-detail");
    let close = bounds_of(cx, &fx, "graph-detail-close");
    assert!(
        close.top() - panel.top() >= px(8.) && close.top() - panel.top() <= px(10.),
        "8px from the top: {close:?} in {panel:?}"
    );
    assert!(
        panel.right() - close.right() >= px(10.) && panel.right() - close.right() <= px(12.),
        "10px from the right: {close:?} in {panel:?}"
    );
    click(cx, &fx, "graph-detail-close");
    assert!(!exists(cx, &fx, "graph-detail"), "closed");

    click(cx, &fx, &row(&second));
    assert!(exists(cx, &fx, "graph-detail"));
    click(cx, &fx, "graph-detail-close");
    assert!(
        !exists(cx, &fx, "graph-detail"),
        "a commit's detail closes too"
    );
    assert!(exists(cx, &fx, &row(&second)), "the row stays");
}

/// GG3-5 (`.stage-btn { opacity: 0 }`, `.detail-file-row:hover
/// .stage-btn { opacity: 1 }`): a row's stage/unstage button is invisible
/// at rest and shows while its row is hovered.
#[gpui_kit::test]
fn inline_stage_buttons_show_on_row_hover_only(cx: &mut TestAppContext) {
    let (fx, _) = commit_panel(cx);
    hover_on(cx, &fx, "graph-header");
    for id in [
        "graph-stage-a.txt",
        "graph-unstage-c.txt",
        "graph-stage-new.txt",
    ] {
        assert!(!snapshot(cx, &fx, id).0, "{id} hidden at rest");
    }
    hover_on(cx, &fx, "graph-file-a.txt");
    assert!(snapshot(cx, &fx, "graph-stage-a.txt").0, "shown on hover");
    assert!(
        !snapshot(cx, &fx, "graph-stage-b.txt").0,
        "another row's stays hidden"
    );
    hover_on(cx, &fx, "graph-file-staged-c.txt");
    assert!(snapshot(cx, &fx, "graph-unstage-c.txt").0);
    assert!(!snapshot(cx, &fx, "graph-stage-a.txt").0);
}

/// GG3-8 (`GitAuthorAvatar.svelte`'s fallback, `avatarFallback`): with
/// avatars shown (the default) every commit row draws a 20px circle in
/// the author's colour with the white initial, 8px before Author; the
/// uncommitted row draws none. Avatars borrow from the message cell: the
/// table's width and the Author column stay where they are at a narrow
/// width. The header menu's Avatars toggles them and persists.
#[gpui_kit::test]
fn author_avatars_draw_the_local_initial_and_borrow_from_the_message(cx: &mut TestAppContext) {
    let (dir, root, o) = repo();
    fs::write(root.join("a.txt"), "dirty\n").unwrap();
    let fx = open_sized(cx, dir, root, 700., 700.);
    run(cx, &fx, CommandId::GitShowGraph);
    let expected = explorer_gpui::domain::git_graph::avatar_fallback("t", "t@t");
    assert_eq!(expected.initial, "T");
    for oid in [&o.second, &o.feature, &o.init] {
        let id = format!("graph-avatar-{oid}");
        assert_eq!(texts_in(cx, &fx, &id), ["T"]);
        let avatar = bounds_of(cx, &fx, &id);
        assert!(
            (avatar.size.width - px(20.)).abs() < px(0.5)
                && (avatar.size.height - px(20.)).abs() < px(0.5),
            "{avatar:?}"
        );
        let author = bounds_of(cx, &fx, &format!("graph-author-{oid}"));
        assert!(
            (author.left() - avatar.right() - px(8.)).abs() < px(0.6),
            "8px before Author: {avatar:?} {author:?}"
        );
        let fill = paint_at(cx, &fx, common::paint::f32_bounds(avatar).center())
            .expect("the circle paints");
        assert!(
            common::paint::same(fill, hex(expected.color)),
            "the author's colour: {fill:?}"
        );
    }
    assert!(
        !exists(cx, &fx, "graph-avatar-*"),
        "none on Uncommitted Changes"
    );

    let header_on = bounds_of(cx, &fx, "graph-header");
    let author_on = bounds_of(cx, &fx, &format!("graph-author-{}", o.second));
    right_click(cx, &fx, "graph-header");
    click(cx, &fx, "graph-toggle-avatars");
    assert!(!exists(cx, &fx, &format!("graph-avatar-{}", o.second)));
    assert!(!cx.read(|cx| AppState::get(cx).store.git_graph.show_avatars));
    let header_off = bounds_of(cx, &fx, "graph-header");
    let author_off = bounds_of(cx, &fx, &format!("graph-author-{}", o.second));
    assert_eq!(
        header_on.size.width, header_off.size.width,
        "avatars never widen the table"
    );
    assert_eq!(author_on.left(), author_off.left(), "Author stays put");
}

// ── Shared status scans and the commit-file cache (#431, A:203) ────────────

fn scm_untracked(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let scm = fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).scm_panel(cx))
        .expect("scm panel open");
    scm.read_with(cx, |s, _| {
        s.state()
            .rows(explorer_gpui::domain::git::Section::Untracked)
            .into_iter()
            .map(|e| e.path.clone())
            .collect()
    })
}

/// One repository change costs one working-tree status scan, shared by the
/// graph's Uncommitted Changes row and the Source Control panel, and both
/// show the change (`git-summary-cache.ts`, #431).
#[gpui_kit::test]
fn one_repository_change_scans_the_status_once_for_graph_and_scm(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_git_status = true));
    run(cx, &fx, CommandId::ToggleScmPanel);
    assert!(exists(cx, &fx, "scm-panel"));
    let runs = |cx: &mut TestAppContext| cx.update(|cx| AppState::get(cx).status_scans.runs());

    for round in 0..2 {
        let name = format!("fresh-{round}.txt");
        fs::write(fx.root.join(&name), "new\n").unwrap();
        let before = runs(cx);
        repo_changed(cx, &fx);
        assert_eq!(
            runs(cx) - before,
            1,
            "round {round}: the graph and the SCM panel shared one scan"
        );
        assert!(
            scm_untracked(cx, &fx).contains(&name),
            "round {round}: the SCM panel shows the new file"
        );
        assert_eq!(row_oids(cx, &fx)[0], "*");
        click(cx, &fx, &row("*"));
        assert!(
            texts_in(cx, &fx, "graph-detail")
                .iter()
                .any(|t| t.contains(&name)),
            "round {round}: the graph's uncommitted row shows the new file"
        );
        click(cx, &fx, &row("*"));
    }
}

/// Every watch that hears a repository change invalidates the snapshot
/// cache when it hears it, never after its debounce: a graph read after
/// the change was heard stays cached, so the next remount paints from the
/// cache (L:505). The order is driven, not left to timers: the change is
/// heard, the graph is reopened (a fresh read), and only then do the
/// debounces of the pane's and the graph's reloads expire.
#[gpui_kit::test]
fn a_graph_read_after_a_change_was_heard_stays_cached(cx: &mut TestAppContext) {
    let (fx, _) = fixture(cx);
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_git_status = true));
    settle(cx, &fx);
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(exists(cx, &fx, "git-graph"));
    let cached = |cx: &mut TestAppContext, fx: &Fixture| {
        cx.update(|cx| {
            AppState::get(cx)
                .git_graph_cache
                .roots()
                .contains(&common::slashed(&fx.root))
        })
    };
    assert!(cached(cx, &fx));

    fs::write(fx.root.join("late.txt"), "late\n").unwrap();
    assert_eq!(
        fx.watcher.changed(&fx.root),
        3,
        "the pane's folder and repository watches and the graph's one lease"
    );
    settle(cx, &fx); // heard everywhere; no debounce has expired
    run(cx, &fx, CommandId::GitShowGraph);
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(exists(cx, &fx, "git-graph"));
    assert!(cached(cx, &fx), "the reopened graph's read is cached");

    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, &fx);
    assert!(
        cached(cx, &fx),
        "a debounce ending after the read does not discard it"
    );
    run(cx, &fx, CommandId::GitShowGraph);
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(graph(cx, &fx).read_with(cx, |g, _| g.hydrated_from_cache()));

    // The review's case: the graph stays shown through the change, its own
    // debounced reload re-caches it, and the remount paints from that.
    fs::write(fx.root.join("later.txt"), "later\n").unwrap();
    assert_eq!(fx.watcher.changed(&fx.root), 3);
    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, &fx);
    assert!(cached(cx, &fx), "re-cached after the change");
    run(cx, &fx, CommandId::GitShowGraph);
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(graph(cx, &fx).read_with(cx, |g, _| g.hydrated_from_cache()));
}

/// A change the pane's watch saw while Source Control was hidden does not
/// linger as the floor of a later refresh: a reload after the panel is
/// shown scans afresh instead of reusing a scan from before a newer change.
#[gpui_kit::test]
fn a_change_seen_while_scm_was_hidden_does_not_weaken_a_later_refresh(cx: &mut TestAppContext) {
    let (fx, _) = fixture(cx);
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_git_status = true));
    settle(cx, &fx);
    assert!(!exists(cx, &fx, "scm-panel"));
    fs::write(fx.root.join("early.txt"), "early\n").unwrap();
    repo_changed(cx, &fx);

    run(cx, &fx, CommandId::ToggleScmPanel);
    assert!(scm_untracked(cx, &fx).contains(&"early.txt".to_string()));
    // A newer change, still inside its debounce, then a plain reload.
    fs::write(fx.root.join("late.txt"), "late\n").unwrap();
    assert!(fx.watcher.changed(&fx.root) > 0);
    run(cx, &fx, CommandId::Refresh);
    assert!(
        scm_untracked(cx, &fx).contains(&"late.txt".to_string()),
        "{:?}",
        scm_untracked(cx, &fx)
    );
}

/// Reopening a commit's details reuses its changed files: a commit never
/// changes, so the second open reads nothing (#431).
#[gpui_kit::test]
fn reopening_a_commits_details_reads_its_files_once(cx: &mut TestAppContext) {
    let (fx, oids) = shown(cx);
    let loads = |cx: &mut TestAppContext| cx.update(|cx| AppState::get(cx).git_commit_files.loads);
    let before = loads(cx);
    click(cx, &fx, &row(&oids.second));
    assert!(texts_in(cx, &fx, "graph-detail")
        .iter()
        .any(|t| t.contains("b.txt")));
    click(cx, &fx, &row(&oids.second));
    click(cx, &fx, &row(&oids.feature));
    click(cx, &fx, &row(&oids.second));
    assert!(texts_in(cx, &fx, "graph-detail")
        .iter()
        .any(|t| t.contains("b.txt")));
    assert_eq!(loads(cx) - before, 2, "second and feature read once each");
}

/// The snapshot cache covers the supported graph fan-out: twelve repositories'
/// graphs hidden and shown again all paint from the cache with no history
/// read, and each keeps a watch that evicts it on change (#505, L:505).
#[gpui_kit::test]
fn twelve_hidden_graphs_remount_from_cache_without_reloading(cx: &mut TestAppContext) {
    let (fx, _) = fixture(cx);
    let mut roots = Vec::new();
    let mut keep = Vec::new();
    for i in 0..12 {
        let (dir, root, _) = repo();
        commit(
            &root,
            "own.txt",
            &format!("{i}\n"),
            &format!("repo {i}"),
            T0 + 900,
        );
        roots.push(root);
        keep.push(dir);
    }
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let show = |cx: &mut TestAppContext, root: &Path| {
        pane.update(cx, |p, cx| p.restore_graph(&s(root), cx));
        settle(cx, &fx);
    };
    for root in &roots {
        show(cx, root);
    }
    let loads =
        |cx: &mut TestAppContext| cx.update(|cx| AppState::get(cx).git_graph_cache.log_loads);
    let before = loads(cx);
    for (i, root) in roots.iter().enumerate() {
        show(cx, root);
        assert!(graph(cx, &fx).read_with(cx, |g, _| g.hydrated_from_cache()));
        assert_eq!(subject(root, "HEAD"), format!("repo {i}"));
        assert_eq!(row_oids(cx, &fx)[0], rev(root, "HEAD"));
    }
    assert_eq!(loads(cx), before, "no graph read its history again");
    assert_eq!(
        cx.update(|cx| AppState::get(cx).git_graph_leases.len()),
        12,
        "each cached repository keeps its watch"
    );
    // A change in a repository whose graph is not shown evicts only its own.
    let first = &roots[0];
    let fresh = commit(first, "late.txt", "late\n", "late change", T0 + 2000);
    assert!(fx.watcher.changed(first) > 0);
    settle(cx, &fx);
    assert!(!cx.update(|cx| AppState::get(cx)
        .git_graph_cache
        .roots()
        .contains(&common::slashed(first))));
    assert_eq!(
        cx.update(|cx| AppState::get(cx).git_graph_cache.roots().len()),
        11
    );
    show(cx, first);
    assert_eq!(row_oids(cx, &fx)[0], fresh);
}

/// GG2 review: a change seen while the first load of a graph runs must
/// not leave that load's snapshot cached. The graph's own watch used to
/// invalidate only after its 300 ms debounce, and the cache's watch is
/// taken only once a snapshot is kept, so hiding the graph inside that
/// window kept a snapshot from before the change and reopening trusted it.
#[gpui_kit::test]
fn a_change_during_the_first_load_keeps_its_snapshot_out_of_the_cache(cx: &mut TestAppContext) {
    let (fx, _) = fixture(cx);
    // Show the graph, and report a change once its read has started
    // (the graph reads after its watch registers, PV-a2-W1) and before any
    // of the read's work has run.
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let (watcher, root) = (fx.watcher.clone(), fx.root.clone());
    let loads =
        |cx: &mut TestAppContext| cx.update(|cx| AppState::get(cx).git_graph_cache.log_loads);
    let before = loads(cx);
    pane.update(cx, |p, cx| p.restore_graph(&s(&root), cx));
    while loads(cx) == before {
        assert!(cx.executor().tick(), "the graph's read never started");
    }
    let heard = watcher.changed(&root);
    assert!(
        heard > 0,
        "the change reaches the graph's watch while its load runs"
    );
    assert_eq!(
        cx.update(|cx| AppState::get(cx).git_graph_cache.roots().len()),
        0,
        "nothing cached yet"
    );
    // The load (history and status scan) finishes; the debounce has not,
    // since the test clock does not advance.
    settle(cx, &fx);
    assert!(exists(cx, &fx, "git-graph"));
    // Hidden inside the debounce window: its reload never runs.
    cx.update_window(fx.handle, |_, w, cx| {
        pane.update(cx, |p, cx| p.toggle_graph(w, cx))
    })
    .unwrap();
    settle(cx, &fx);
    assert!(!exists(cx, &fx, "git-graph"));
    assert!(
        cx.update(|cx| !AppState::get(cx)
            .git_graph_cache
            .roots()
            .contains(&common::slashed(&fx.root))),
        "nothing read before the change is cached"
    );
    let loads = cx.update(|cx| AppState::get(cx).git_graph_cache.log_loads);
    run(cx, &fx, CommandId::GitShowGraph);
    assert_eq!(
        cx.update(|cx| AppState::get(cx).git_graph_cache.log_loads),
        loads + 1,
        "reopening reads the history again"
    );
}

/// The staged and unstaged diffs of one file open independently, one at a
/// time, and unstaging retires the stale working-tree patch
/// (`e2e-tauri/specs/git-cache-lifetime.spec.ts`).
#[gpui_kit::test]
fn staged_and_unstaged_diffs_of_one_file_open_independently(cx: &mut TestAppContext) {
    let (dir, root, _) = repo();
    commit(
        &root,
        "partial.txt",
        "base content\n",
        "partial file base",
        T0 + 300,
    );
    fs::write(root.join("partial.txt"), "staged content\n").unwrap();
    git(&root, &["add", "partial.txt"]);
    fs::write(root.join("partial.txt"), "working content\n").unwrap();
    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    click(cx, &fx, &row("*"));
    let diff = |cx: &mut TestAppContext| texts_in(cx, &fx, "graph-file-diff-lines").join("\n");

    click(cx, &fx, "graph-file-staged-partial.txt");
    let staged = diff(cx);
    assert!(staged.contains("staged content") && staged.contains("base content"));
    assert!(!staged.contains("working content"), "{staged}");

    click(cx, &fx, "graph-file-partial.txt");
    let unstaged = diff(cx);
    assert!(unstaged.contains("working content") && unstaged.contains("staged content"));
    assert!(!unstaged.contains("base content"), "{unstaged}");
    assert_eq!(
        cx.update_window(fx.handle, |_, w, _| w.find_all("graph-file-diff").len())
            .unwrap(),
        1,
        "one diff at a time"
    );

    // Unstaging changes what the still-listed working row means: its patch
    // closes, and reopening it diffs against the commit.
    click(cx, &fx, "graph-stage-all-staged");
    assert!(!exists(cx, &fx, "graph-file-diff"));
    click(cx, &fx, "graph-file-partial.txt");
    let reopened = diff(cx);
    assert!(reopened.contains("working content") && reopened.contains("base content"));
    assert!(!reopened.contains("staged content"), "{reopened}");
}

/// The graph's repository watch registers on the blocking pool, never the
/// UI thread (PV-a2-W1), and the graph reads its history once watched:
/// while the registration hangs the window answers and the graph can be
/// closed; the late registration is then dropped when it lands.
#[gpui_kit::test]
fn a_hung_graph_watch_registration_leaves_the_window_working(cx: &mut TestAppContext) {
    let (fx, _) = fixture(cx);
    let before = fx.watcher.live(&fx.root);
    fx.watcher.stall(&fx.root);
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(exists(cx, &fx, "git-graph"));
    assert!(row_oids(cx, &fx).is_empty(), "read once it is watched");
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(!exists(cx, &fx, "git-graph"), "closes while it hangs");
    fx.watcher.release(&fx.root);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    settle(cx, &fx);
    assert_eq!(
        fx.watcher.live(&fx.root),
        before,
        "the late registration is dropped"
    );
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(!row_oids(cx, &fx).is_empty());
    assert!(
        fx.watcher.live(&fx.root) > before,
        "shown again, it is watched"
    );
}

/// A cached snapshot is trusted on remount only while its watch lease
/// listens: a lease whose registration still hangs (PV-a2-W1) heard
/// nothing, so the remount reads the history again.
#[gpui_kit::test]
fn a_lease_still_registering_does_not_vouch_for_a_snapshot(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(!exists(cx, &fx, "git-graph"));
    assert!(cx.update(|cx| !AppState::get(cx).git_graph_cache.is_empty()));
    fx.watcher.stall(&fx.root);
    cx.update(|cx| {
        cx.global_mut::<AppState>().git_graph_leases.clear();
        explorer_gpui::ui::git_graph::lease_cached_repos(cx);
    });
    settle(cx, &fx);
    let loads =
        |cx: &mut TestAppContext| cx.update(|cx| AppState::get(cx).git_graph_cache.log_loads);
    let before = loads(cx);
    run(cx, &fx, CommandId::GitShowGraph);
    fx.watcher.release(&fx.root);
    settle(cx, &fx);
    assert_eq!(loads(cx), before + 1, "the remount read its history again");
}

/// DV2 review: a graph painted from the cache while its own watch registers
/// reads again when the watch lands if the lease heard a change meanwhile.
#[gpui_kit::test]
fn a_cached_graph_reads_a_change_heard_while_its_watch_registers(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(!exists(cx, &fx, "git-graph"));
    assert!(cx.update(|cx| !AppState::get(cx).git_graph_cache.is_empty()));
    fx.watcher.stall(&fx.root);
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(exists(cx, &fx, "git-graph"));
    assert!(
        graph(cx, &fx).read_with(cx, |g, _| g.hydrated_from_cache()),
        "hydrated"
    );
    let new = commit(&fx.root, "n.txt", "n\n", "brand new", T0 + 5000);
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, &fx);
    fx.watcher.release(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    let rows = row_oids(cx, &fx);
    assert_eq!(
        rows.first(),
        Some(&new),
        "the open graph shows the new commit"
    );
}

/// DV2 review: a lease that lands after its graph closed and the pane left
/// the repository (nothing covered the gap) evicts the root's snapshots, so
/// a reopened graph shows a commit made in the gap.
#[gpui_kit::test]
fn a_lease_landing_after_a_gap_does_not_vouch_for_the_snapshot(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(!exists(cx, &fx, "git-graph"));
    // A lease still registering when its graph went away.
    fx.watcher.stall(&fx.root);
    cx.update(|cx| {
        cx.global_mut::<AppState>().git_graph_leases.clear();
        explorer_gpui::ui::git_graph::lease_cached_repos(cx);
    });
    settle(cx, &fx);
    // Leave the repository so the pane's own repo watch goes too.
    let parent = s(fx.root.parent().unwrap());
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    pane.update(cx, |p, cx| p.navigate(&parent, cx));
    settle(cx, &fx);
    let new = commit(&fx.root, "n.txt", "n\n", "brand new", T0 + 5000);
    fx.watcher.changed(&fx.root);
    fx.watcher.release(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    let root = s(&fx.root);
    pane.update(cx, |p, cx| p.navigate(&root, cx));
    settle(cx, &fx);
    run(cx, &fx, CommandId::GitShowGraph);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    let rows = row_oids(cx, &fx);
    assert_eq!(
        rows.first(),
        Some(&new),
        "the reopened graph shows the new commit"
    );
}

/// SUB-2: an open graph holds its repository's lease, which keeps hearing
/// changes after the first: a change while the graph showed, then one
/// after it closed, and the reopened graph shows the second.
#[gpui_kit::test]
fn a_lease_hears_every_change_while_its_graph_shows_and_after(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    commit(&fx.root, "m.txt", "m\n", "while shown", T0 + 4000);
    repo_changed(cx, &fx);
    assert!(cx.update(|cx| !AppState::get(cx).git_graph_cache.is_empty()));
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(!exists(cx, &fx, "git-graph"));
    let new = commit(&fx.root, "n.txt", "n\n", "after closing", T0 + 5000);
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    run(cx, &fx, CommandId::GitShowGraph);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    assert_eq!(row_oids(cx, &fx).first(), Some(&new), "the reopened graph");
}

/// A graph lease the platform refused is asked for again at the next lease
/// update, instead of keeping a slot that hears nothing (PV-a2-W1).
#[gpui_kit::test]
fn a_refused_graph_lease_is_tried_again(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    fx.watcher.refuse(&fx.root, true);
    cx.update(|cx| {
        cx.global_mut::<AppState>().git_graph_leases.clear();
        explorer_gpui::ui::git_graph::lease_cached_repos(cx);
    });
    settle(cx, &fx);
    let root = common::slashed(&fx.root);
    let listening = |cx: &mut TestAppContext| {
        let root = root.clone();
        cx.update(move |cx| {
            AppState::get(cx)
                .git_graph_leases
                .get(&root)
                .is_some_and(|l| l.listening())
        })
    };
    assert!(!listening(cx), "refused");
    fx.watcher.refuse(&fx.root, false);
    cx.update(explorer_gpui::ui::git_graph::lease_cached_repos);
    settle(cx, &fx);
    assert!(listening(cx), "the next update leased it");
}

/// A graph whose lease the platform refuses still reads its repository.
#[gpui_kit::test]
fn a_graph_without_a_watch_still_shows_its_history(cx: &mut TestAppContext) {
    let (fx, o) = fixture(cx);
    fx.watcher.refuse(&fx.root, true);
    run(cx, &fx, CommandId::GitShowGraph);
    assert_eq!(row_oids(cx, &fx), [o.feature, o.second, o.init]);
}

/// A:202 (#432): a reload asked for while another is loading is never
/// dropped, however far the earlier one got: the later one lands and shows
/// what changed in between. The rounds are many because only a commit between
/// the first one's walk and its landing tells the two apart.
#[gpui_kit::test]
fn a_reload_asked_for_mid_load_supersedes_it_and_lands(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    let g = graph(cx, &fx);
    for round in 0..24 {
        let ticks = round % 4;
        g.update(cx, |g, cx| g.reload(cx));
        for _ in 0..ticks {
            cx.executor().tick();
        }
        let msg = format!("round {round}");
        let new = commit(&fx.root, "c.txt", &msg, &msg, T0 + 1000 + round);
        g.update(cx, |g, cx| g.reload(cx));
        settle(cx, &fx);
        assert_eq!(
            row_oids(cx, &fx)[0],
            new,
            "round {round}: {ticks} steps into the first"
        );
    }
}

/// A page still loading when the filter changes never lands on the filtered
/// history.
#[gpui_kit::test]
fn a_page_in_flight_does_not_land_on_a_reloaded_history(cx: &mut TestAppContext) {
    let (dir, root, _) = linear_repo(750);
    let own = commit(&root, "own.txt", "own\n", "own", T0 + 9000);
    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    press(cx, &fx, "end");
    let g = graph(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| {
        w.press("end", cx);
        assert!(g.read(cx).state().loading_more(), "a page is loading");
        g.update(cx, |g, cx| g.show_file_history("own.txt", w, cx));
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(row_oids(cx, &fx), [own]);
}

/// Selecting a commit drops a merge-base jump, but not the reload the jump
/// started when it cleared the history filters.
#[gpui_kit::test]
fn dropping_a_merge_base_jump_keeps_the_history_it_unfiltered(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    let g = graph(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| {
        g.update(cx, |g, cx| g.show_file_history("f.txt", w, cx));
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(row_oids(cx, &fx), std::slice::from_ref(&o.feature));
    cx.update_window(fx.handle, |_, w, cx| {
        g.update(cx, |g, cx| {
            let head = |name: &str| Some(format!("refs/heads/{name}"));
            g.set_merge_base_branches(head("main"), head("feature"), cx);
            g.jump_to_merge_base(w, cx);
        });
    })
    .unwrap();
    while !g.read_with(cx, |g, _| g.file_filter().is_empty()) {
        assert!(cx.executor().tick(), "the jump never cleared the filter");
    }
    g.update(cx, |g, cx| g.select(&o.feature, cx));
    settle(cx, &fx);
    assert_eq!(selected(cx, &fx).as_ref(), Some(&o.feature));
    assert_eq!(row_oids(cx, &fx), [o.feature, o.second, o.init]);
}

/// `zoom-positioning.spec.ts` "git graph commit menu opens at the cursor
/// while zoomed (#221)", with the 100% control: the commit menu's corner is
/// the pointer.
#[gpui_kit::test]
fn the_commit_menu_opens_at_the_pointer_while_zoomed(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    for zoom in [150, 100] {
        set_zoom(cx, &fx, zoom);
        let id = row(&o.second);
        let at = bounds_of(cx, &fx, &id).center();
        right_click(cx, &fx, &id);
        let menu = bounds_of(cx, &fx, "popup-menu");
        assert!(
            (f32::from(menu.left() - at.x)).abs() <= 2.
                && (f32::from(menu.top() - at.y)).abs() <= 2.,
            "{zoom}%: {menu:?} at {at:?}"
        );
        press(cx, &fx, "escape");
    }
}

/// PIX-2(d) (`GitGraphColumnMenu.svelte`, `GitGraphCommitMenu.svelte`):
/// `.commit-menu` and its `.menu-item` buttons set `--font-size-body`
/// (14px) on a `<button>`'s normal line, so a row is 5px padding round
/// 14 x 1.21: 26.9px, 37.7 at 140% (parity git-graph-column-menu: Author
/// y40, Date 78). The shell drew 12px text on the page's 1.5 line (28px
/// rows, 39 at 140%), and its menu came out 54px narrower. Its corner is
/// the pointer at either zoom (#2146: the WebView's sat right of it).
#[gpui_kit::test]
fn the_column_menu_takes_the_webviews_14px_type(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    for zoom in [100u32, 140] {
        set_zoom(cx, &fx, zoom);
        let at = bounds_of(cx, &fx, "graph-header").center();
        right_click(cx, &fx, "graph-header");
        // #2146 (3): the menu opens at the pointer under zoom.
        let corner = bounds_of(cx, &fx, "graph-column-menu").origin;
        assert!(
            (corner.x - at.x).abs() <= px(2.) && (corner.y - at.y).abs() <= px(2.),
            "{zoom}%: menu at {corner:?}, pointer {at:?}"
        );
        let z = zoom as f32 / 100.;
        let rows: Vec<_> = ["graph-col-author", "graph-col-date", "graph-col-commit"]
            .iter()
            .map(|id| bounds_of(cx, &fx, id))
            .collect();
        for r in &rows {
            let h = f32::from(r.size.height) / z;
            assert!((h - 26.94).abs() <= 0.6, "{zoom}%: row {h} design px");
        }
        let pitch = f32::from(rows[2].top() - rows[0].top()) / 2. / z;
        assert!((pitch - 26.94).abs() <= 0.6, "{zoom}%: pitch {pitch}");
        // "Mute base-update merges" at 14px, its check gutter and padding:
        // the menu is wider than its 232px floor.
        let menu = bounds_of(cx, &fx, "graph-column-menu");
        let w = f32::from(menu.size.width) / z;
        assert!(w > 232. + 20., "{zoom}%: menu {w} design px wide");
        press(cx, &fx, "escape");
    }
}

/// PIX-3(j), parity git-graph-column-menu: the menu was 55 device px (40
/// design px at 140%) narrower than the WebView's. `.gravatar-option
/// small { max-width: 290px }` caps the caption's own box, which sits in
/// the row after the 12px check and its 8px gap, so the widest row is
/// 10 + 12 + 8 + 290 + 10 and the menu 4 + 330 + 4 inside its 1px border:
/// 340px (headless WebKit). The shell capped the caption's box with its
/// 30px indent inside, so the text wrapped at 250 and the menu was 300.
#[gpui_kit::test]
fn the_column_menu_is_as_wide_as_its_290px_gravatar_caption(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    for zoom in [100u32, 140] {
        set_zoom(cx, &fx, zoom);
        right_click(cx, &fx, "graph-header");
        let z = zoom as f32 / 100.;
        let menu = bounds_of(cx, &fx, "graph-column-menu");
        let w = f32::from(menu.size.width) / z;
        assert!((w - 340.).abs() <= 1., "{zoom}%: menu {w} design px wide");
        let note = bounds_of(cx, &fx, "graph-gravatar-note");
        let label = bounds_of(cx, &fx, "graph-col-author");
        let inset = f32::from(note.left() - label.left()) / z;
        let width = f32::from(note.size.width) / z;
        assert!(
            (inset - 30.).abs() <= 1. && (width - 290.).abs() <= 1.,
            "{zoom}%: the caption {inset}px in, {width}px wide"
        );
        press(cx, &fx, "escape");
    }
}

/// PIX-2(e) (`GitGraphCommitDetail.svelte`): `.file-status` colours only
/// A, M, D, R/C and T (`.s-A` ...); an untracked file's `U` has no rule and
/// inherits the row's text colour (`.detail-file { color: inherit }`), the
/// primary text (parity git-graph-uncommitted: #53676d in selenized-light,
/// where the shell drew it in the accent).
#[gpui_kit::test]
fn an_untracked_files_status_letter_takes_the_rows_text_colour(cx: &mut TestAppContext) {
    let (fx, _) = commit_panel(cx);
    let want = ElementId::from(SharedString::from("graph-file-new.txt"));
    let colour = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|t| t.path().contains(&want) && t.text() == "U")
                .map(|t| t.color())
        })
        .unwrap()
        .expect("the U letter");
    use explorer_gpui::ui::theme::Tokens;
    let primary = cx.read(|cx| Tokens::get(cx).c(|t| t.text_primary));
    assert_eq!(colour, primary);
}

/// PIX-3(d): `.git-graph-view` paints no background of its own
/// (`GitGraphView.svelte`): the pane's surface shows under the graph, as
/// under the file list (#13171f under aurora, where the graph painted the
/// window's #0d1117).
#[gpui_kit::test]
fn the_graph_body_shows_the_panes_surface(cx: &mut TestAppContext) {
    let (fx, _) = fixture(cx);
    cx.update(|cx| AppState::update_settings(cx, |s| s.theme = "aurora".into()));
    settle(cx, &fx);
    let pane = bounds_of(cx, &fx, "explorer-pane");
    let probe = gpui_kit::point(f32::from(pane.center().x), f32::from(pane.bottom()) - 40.);
    let list = paint_at(cx, &fx, probe).expect("the list's surface");
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(exists(cx, &fx, "git-graph"), "graph shown");
    let graph = paint_at(cx, &fx, probe).expect("the graph's body");
    assert!(
        common::paint::same(graph, list),
        "the graph's body {graph:?} is the pane's {list:?}"
    );
}

/// PIX-3(e) (`git-graph-uncommitted`, run 2026-12-14-041742): `.detail-file`
/// aligns its cells' baselines, and `.file-path`'s baseline is its first
/// item's. A file at the repository's root has an empty `.file-dir`, which
/// has no line box, so its baseline is synthesized at its bottom edge: the
/// status letter drops by the part of its line under the baseline (8px at
/// 140%) and the row grows by as much, so UNTRACKED sat 8px and the rows
/// below it 16px lower in the WebView. A file in a folder keeps the letter
/// level with its name on a 25px row.
#[gpui_kit::test]
fn a_root_files_status_letter_drops_below_its_name(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    fs::create_dir(fx.root.join("src")).unwrap();
    commit(&fx.root, "src/d.txt", "d\n", "dir file", T0 + 300);
    fs::write(fx.root.join("src/d.txt"), "d\nchanged\n").unwrap();
    fs::write(fx.root.join("a.txt"), "a\nchanged\n").unwrap();
    repo_changed(cx, &fx);
    click(
        cx,
        &fx,
        &row(explorer_gpui::domain::git_graph::UNCOMMITTED_OID),
    );
    settle(cx, &fx);
    for zoom in [100u32, 140] {
        set_zoom(cx, &fx, zoom);
        let z = zoom as f32 / 100.;
        let cell = |cx: &mut TestAppContext, path: &str| {
            (
                bounds_of(cx, &fx, &format!("graph-file-{path}")),
                bounds_of(cx, &fx, &format!("graph-file-status-{path}")),
                bounds_of(cx, &fx, &format!("graph-file-name-{path}")),
            )
        };
        let (row, status, name) = cell(cx, "src/d.txt");
        assert!(
            (row.size.height - px(25. * z)).abs() <= px(1.),
            "{zoom}%: a folder's file keeps the 25px row: {row:?}"
        );
        assert!(
            (status.top() - name.top()).abs() <= px(0.5),
            "{zoom}%: its letter is level with its name: {status:?} {name:?}"
        );
        let (row, status, name) = cell(cx, "a.txt");
        let drop = f32::from(status.top() - name.top()) / z;
        // Inter 14px on a 21px line: 2px half-leading plus a 3.4px descent.
        assert!(
            (4.9..=6.).contains(&drop),
            "{zoom}%: a root file's letter drops {drop}px below its name"
        );
        assert!(
            (f32::from(row.size.height) / z - 25. - drop).abs() <= 1.,
            "{zoom}%: and its row grows by as much: {row:?}"
        );
    }
}

/// PIX-3(e): `.commit-box-input` types (and shows its placeholder) at
/// `--font-size-body`, 14px; the kit's extra-small textarea drew 12px
/// (the placeholder ~15px tall at 140% where the WebView's is ~18px).
#[gpui_kit::test]
fn the_commit_message_types_at_the_body_size(cx: &mut TestAppContext) {
    let (fx, g) = commit_panel(cx);
    let input = g
        .read_with(cx, |g, _| g.commit_message_input())
        .expect("commit textarea");
    cx.update_window(fx.handle, |_, w, cx| {
        input.update(cx, |s, cx| s.set_value("MMMMMMMMMM", w, cx));
    })
    .unwrap();
    for zoom in [100u32, 140] {
        set_zoom(cx, &fx, zoom);
        let z = zoom as f32 / 100.;
        // Where a click starts placing the caret after the tenth M: half
        // way across it.
        let row = cx.read(|cx| input.read(cx).row_bounds(0).expect("laid out"));
        let y = row.center().y;
        let start = f32::from(row.left());
        let width = (0..2400)
            .map(|k| start + k as f32 * 0.25)
            .find(|&x| {
                cx.read(|cx| {
                    matches!(
                        input
                            .read(cx)
                            .hit_test(gpui_kit::point(px(x), y))
                            .map(|h| h.area),
                        Some(gpui_kit::component::input::InputHitArea::Text { offset: 10, .. })
                    )
                })
            })
            .expect("the text ends")
            - start;
        let advance = cx.read(|cx| {
            let ts = cx.text_system();
            let id = ts.resolve_font(&gpui_kit::font(explorer_gpui::ui::theme::UI_FONT));
            f32::from(ts.advance(id, px(14. * z), 'M').unwrap().width)
        });
        // The row starts at the box's inner edge, a few px before the text.
        let over = width - 9.5 * advance;
        assert!(
            (0.0..=6. * z).contains(&over),
            "{zoom}%: nine and a half Ms span {width}px, at 14px {}px",
            9.5 * advance
        );
    }
}

// ── git-graph-date-column.spec.ts (#2101) ───────────────────────────────────

/// The widest short date of any month in `locale` fits the Date column's
/// default width at 80%, 100% and 150% zoom: shaped in the UI font with the
/// column's tabular figures, so a dated row never spills into its neighbour.
#[gpui_kit::test]
fn the_date_default_fits_the_widest_date_of_every_locale_and_zoom(cx: &mut TestAppContext) {
    use explorer_gpui::domain::git_graph::{
        date_column_default, format_graph_date_locale, DateLocale, GRAPH_ROW_FONT_PX,
    };
    use gpui_kit::{font, SharedString, TextRun};
    let (fx, _) = shown(cx);
    let locales = [
        DateLocale::EnUs,
        DateLocale::EnDayFirst,
        DateLocale::De,
        DateLocale::Fr,
        DateLocale::Es,
        DateLocale::It,
        DateLocale::Pt,
        DateLocale::Nl,
        DateLocale::Pl,
        DateLocale::Ru,
        DateLocale::Uk,
        DateLocale::Sv,
        DateLocale::Da,
        DateLocale::Nb,
        DateLocale::Fi,
        DateLocale::Cs,
        DateLocale::Tr,
        DateLocale::Ja,
        DateLocale::Zh,
        DateLocale::Ko,
    ];
    // The 28th of each month of 2026, far from `now` so none reads as an age.
    let jan_1 = 1_767_225_600_i64;
    let months = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let days: Vec<i64> = months
        .iter()
        .scan(0, |before, len| {
            let day = jan_1 + (*before + 27) * 86_400;
            *before += len;
            Some(day)
        })
        .collect();
    let now_ms = 4_102_444_800_000;
    for zoom in [80., 100., 150.] {
        for locale in locales {
            let (widest, text) = days
                .iter()
                .map(|&d| {
                    let text = format_graph_date_locale(d, now_ms, locale);
                    let width = cx
                        .update_window(fx.handle, |_, w, cx| {
                            let mut face = font(explorer_gpui::ui::theme::ui_font_family(cx));
                            face.features = explorer_gpui::ui::theme::tabular_nums();
                            let run = TextRun {
                                len: text.len(),
                                font: face,
                                color: gpui_kit::black(),
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            };
                            f32::from(
                                w.text_system()
                                    .shape_line(
                                        SharedString::from(text.clone()),
                                        px(GRAPH_ROW_FONT_PX * zoom / 100.),
                                        &[run],
                                        None,
                                    )
                                    .width,
                            )
                        })
                        .unwrap();
                    (width, text)
                })
                .fold((0f32, String::new()), |a, b| if b.0 > a.0 { b } else { a });
            let column = date_column_default(locale) * zoom / 100.;
            assert!(
                widest <= column,
                "{locale:?} at {zoom}%: {text:?} is {widest}px in a {column}px column"
            );
        }
    }
}

/// GG3-9 (parity git-lab-graph): a row is 28px, 39.2 at 140%, which
/// WebKit stacks at rounded multiples of 39.2. Each row rounded to 39 drew
/// row 12 four pixels above the WebView's. Lane canvases of neighbours
/// meet edge to edge, so the lines run unbroken through the rows.
#[gpui_kit::test]
fn rows_stack_at_the_fractional_pitch_with_their_lanes_abutting(cx: &mut TestAppContext) {
    let (dir, root, _) = repo();
    for i in 0..20 {
        commit(
            &root,
            "n.txt",
            &format!("{i}\n"),
            &format!("n{i}"),
            T0 + 1000 + i,
        );
    }
    let fx = open(cx, dir, root);
    run(cx, &fx, CommandId::GitShowGraph);
    set_zoom(cx, &fx, 140);
    let oids = row_oids(cx, &fx);
    assert!(oids.len() >= 20);
    let top0 = bounds_of(cx, &fx, &row(&oids[0])).top();
    let mut prev_lanes_bottom = None;
    for (n, oid) in oids.iter().enumerate().take(18) {
        let top = f32::from(bounds_of(cx, &fx, &row(oid)).top() - top0);
        assert!(
            (top - n as f32 * 39.2).abs() <= 0.5,
            "row {n} at {top}, WebKit {}",
            n as f32 * 39.2
        );
        let lanes = bounds_of(cx, &fx, &format!("graph-lanes-{oid}"));
        if let Some(bottom) = prev_lanes_bottom {
            assert_eq!(lanes.top(), bottom, "row {n}'s lanes meet the row above's");
        }
        prev_lanes_bottom = Some(lanes.bottom());
    }
}

/// In Bevel (#2388) the bars are opaque: with both showing, neither covers
/// the other's arrow button, and the rows end above the horizontal one.
#[gpui_kit::test]
fn bevel_bars_leave_each_other_and_the_rows_clear(cx: &mut TestAppContext) {
    let (dir, root, _) = repo();
    // Rows past the window's height: three are not.
    for i in 0..20 {
        commit(
            &root,
            "n.txt",
            &format!("{i}\n"),
            &format!("n{i}"),
            T0 + 1000 + i,
        );
    }
    let fx = open_sized(cx, dir, root, 620., 400.);
    cx.update(|cx| {
        AppState::update_settings(cx, |s| s.layout_theme = "bevel".into());
        AppState::update_store(cx, |s| {
            s.git_graph.graph_width = Some(360.0);
            s.git_graph.show_parent = true;
        });
    });
    set_zoom(cx, &fx, 100);
    run(cx, &fx, CommandId::GitShowGraph);
    settle(cx, &fx);
    // The sidebar can have a bar of its own.
    let arrow = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(fx.handle, |_, w, _| {
            w.within("git-graph").try_find(id).map(|e| e.bounds())
        })
        .unwrap()
        .expect("the graph's own bar")
    };
    let down = arrow(cx, "scroll-down");
    let right = arrow(cx, "scroll-right");
    assert!(!down.intersects(&right), "{down:?} {right:?}");
    let table = bounds_of(cx, &fx, "graph-table-scroll");
    assert!(table.bottom() <= right.top(), "{table:?} {right:?}");
}

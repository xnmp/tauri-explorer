//! Headless UI tests for the commit graph (`git.showGraph`) against REAL
//! temp repositories driven with the git CLI. Assertions read what the
//! window painted (rows, ref chips, detail files, modal titles) and what git
//! reports afterwards (refs, HEAD, files).

mod common;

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
    explorer_gpui::domain::wire::to_wire(p)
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
    let root = fs::canonicalize(dir.path()).unwrap().join("work");
    fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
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
    (fx, oids)
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 4);
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run(id));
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

fn click(cx: &mut TestAppContext, fx: &Fixture, id: &str) {
    let id = ElementId::from(SharedString::from(id.to_string()));
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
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
    explorer_gpui::domain::git_graph::format_graph_date(
        T0,
        explorer_gpui::ui::app_state::AppState::now_ms(),
        explorer_gpui::domain::git_graph::DateStyle::from_env(),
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
    assert_eq!(
        texts_in(cx, &fx, &row(&o.feature)),
        ["feature", "feature work", date().as_str()]
    );
    assert_eq!(
        texts_in(cx, &fx, &row(&o.second)),
        ["main", "second", date().as_str()]
    );
    assert_eq!(
        texts_in(cx, &fx, &row(&o.init)),
        ["v1", "init", date().as_str()]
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
    let root = fs::canonicalize(dir.path()).unwrap();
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
        w.dispatch_action(Box::new(Run(CommandId::GitShowGraph)), cx)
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
            w.dispatch_action(Box::new(Run(CommandId::GitShowGraph)), cx)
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
#[gpui_kit::test]
fn the_open_graph_follows_the_pane_to_another_repository_or_closes(cx: &mut TestAppContext) {
    let (fx, _) = shown(cx);
    let (_other_dir, other, _) = repo();
    let navigate = |cx: &mut TestAppContext, to: &Path| {
        let to = s(to);
        fx.ws.update(cx, |ws, cx| ws.navigate_active(&to, cx));
        settle(cx, &fx);
    };
    navigate(cx, &other);
    assert_eq!(
        graph(cx, &fx).read_with(cx, |g, _| g.root().to_string()),
        s(&other),
        "the graph follows into the other repository"
    );
    let plain = tempfile::tempdir().unwrap();
    fs::write(plain.path().join("loose.txt"), "x").unwrap();
    navigate(cx, &fs::canonicalize(plain.path()).unwrap());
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
        ["HEAD", "v1", "init", date().as_str()],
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
    assert_eq!(
        texts_in(cx, &fx, &row("*")),
        ["Uncommitted Changes (1)", ""]
    );
    click(cx, &fx, &row("*"));
    assert_eq!(texts_in(cx, &fx, "graph-detail"), ["M a.txt"]);
}

/// A long changed-file path stays on one line: the folder part truncates
/// first and the file name stays whole inside the panel (`85312a65a`).
#[gpui_kit::test]
fn a_long_changed_file_path_truncates_on_one_line_keeping_its_name(cx: &mut TestAppContext) {
    let (dir, root, _) = repo();
    let folder = "src/lib/components/experimental/deeply/nested/generated/".repeat(4);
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
    assert!(row_box.size.height <= px(21.), "one line: {row_box:?}");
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
    assert_eq!(texts_in(cx, &fx, "graph-detail"), ["A b.txt"]);
    press(cx, &fx, "down");
    assert_eq!(selected(cx, &fx).as_deref(), Some(o.init.as_str()));
    assert_eq!(texts_in(cx, &fx, "graph-detail"), ["A a.txt"]);
    press(cx, &fx, "home");
    assert_eq!(selected(cx, &fx).as_deref(), Some(o.feature.as_str()));
    assert_eq!(texts_in(cx, &fx, "graph-detail"), ["A f.txt"]);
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
    assert_eq!(texts_in(cx, &fx, "graph-detail"), ["A a.txt"]);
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
        ["main", "third", date().as_str()]
    );
    assert_eq!(
        texts_in(cx, &fx, &row(&o.second)),
        ["second", date().as_str()],
        "main's chip moved"
    );
}

// ── Row actions ─────────────────────────────────────────────────────────────

#[gpui_kit::test]
fn create_branch_and_tag_from_a_row(cx: &mut TestAppContext) {
    let (fx, o) = shown(cx);
    let toasts = record_toasts(cx, &fx);
    menu(cx, &fx, &o.init, M_CREATE_BRANCH);
    assert_eq!(texts_in(cx, &fx, "graph-modal"), ["New branch name"]);
    answer_prompt(cx, &fx, "topic");
    assert!(!exists(cx, &fx, "graph-modal"));
    assert_eq!(rev(&fx.root, "topic"), o.init);
    assert_eq!(head_branch(&fx.root), "main", "creating does not switch");
    assert!(exists(cx, &fx, "graph-ref-branch-topic"));
    assert!(has_toast(&toasts, ToastKind::Success, "Create branch done"));

    menu(cx, &fx, &o.second, M_CREATE_TAG);
    assert_eq!(texts_in(cx, &fx, "graph-modal"), ["New tag name"]);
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
        ["Rename branch 'feature'"]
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
        ["Reset current branch to \u{201c}init\u{201d}"]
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
        ["Delete branch 'feature'"]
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
        ["origin/main", "upstream", date().as_str()]
    );
    assert_eq!(
        texts_in(cx, &fx, &row(&rx)),
        ["origin/remote-x", "remote x", date().as_str()]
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
    // The path field takes focus as the bar opens.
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
    assert_eq!(texts_in(cx, &fx, "graph-detail"), ["A a.txt"]);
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
    let root = fs::canonicalize(dir.path()).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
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

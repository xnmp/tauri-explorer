//! A workspace window over a REAL temp repository with the commit graph,
//! for the graph suites that run network operations (pull, fetch, push),
//! PR features and avatars. Remotes are local bare repositories; nothing
//! reaches a network.
#![allow(dead_code)] // Each suite uses part of it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::git_graph::GitGraphView;
use explorer_gpui::ui::pane::{PaneEvent, ToastKind};
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Point, SharedString,
    TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

pub const T0: i64 = 1_700_000_000;

pub struct Fixture {
    pub _dir: TempDir,
    pub root: PathBuf,
    pub handle: AnyWindowHandle,
    pub ws: Entity<WorkspaceView>,
    pub watcher: ManualWatcher,
}

pub fn wire(p: &Path) -> String {
    explorer_gpui::domain::wire::to_wire(p)
}

/// `git` in `dir` with a fixed identity, no signing, and no token or
/// GitHub CLI configuration inherited from the host.
pub fn git_env(dir: &Path, args: &[&str], time: Option<i64>) -> String {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .env_remove("GITHUB_TOKEN")
        .env_remove("GH_TOKEN")
        .env_remove("GH_CONFIG_DIR")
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

pub fn git(dir: &Path, args: &[&str]) -> String {
    git_env(dir, args, None)
}

pub fn rev(dir: &Path, name: &str) -> String {
    git(dir, &["rev-parse", name]).trim().to_string()
}

pub fn commit(dir: &Path, file: &str, body: &str, msg: &str, time: i64) -> String {
    fs::write(dir.join(file), body).unwrap();
    git(dir, &["add", "-A"]);
    git_env(dir, &["commit", "-q", "-m", msg], Some(time));
    rev(dir, "HEAD")
}

pub fn ref_exists(root: &Path, name: &str) -> bool {
    Command::new("git")
        .current_dir(root)
        .args(["rev-parse", "--verify", "-q", name])
        .output()
        .unwrap()
        .status
        .success()
}

/// `<tmp>/work` (main: `init` ← `second`) cloned to the bare
/// `<tmp>/origin.git`, with main tracking `origin/main`, and the peer clone
/// `<tmp>/other`.
pub fn repo_with_origin() -> (TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let base = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let root = base.join("work");
    fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["config", "user.name", "t"]);
    git(&root, &["config", "user.email", "t@t"]);
    commit(&root, "a.txt", "a\n", "init", T0);
    commit(&root, "b.txt", "b\n", "second", T0 + 100);
    git(&base, &["clone", "-q", "--bare", "work", "origin.git"]);
    git(&root, &["remote", "add", "origin", "../origin.git"]);
    git(&root, &["fetch", "-q", "origin"]);
    git(&root, &["branch", "-q", "-u", "origin/main", "main"]);
    git(&base, &["clone", "-q", "origin.git", "other"]);
    let other = base.join("other");
    git(&other, &["config", "user.name", "t"]);
    git(&other, &["config", "user.email", "t@t"]);
    (dir, root, other)
}

/// Makes every fetch from `remote` of `root` wait at the remote's
/// upload-pack until [`Gate::open`] (or until the fetch is cancelled, which
/// kills it). The wrapper is read by `sh`, never executed itself. A gate
/// opens when dropped, and its wrapper stops waiting once the repository is
/// gone, so a failing test leaks no `git` process.
pub struct Gate {
    pub started: PathBuf,
    open: PathBuf,
}

impl Gate {
    pub fn fetches(root: &Path, remote: &str) -> Gate {
        Gate::install(root, remote, "uploadpack", "git-upload-pack")
    }

    pub fn pushes(root: &Path, remote: &str) -> Gate {
        Gate::install(root, remote, "receivepack", "git-receive-pack")
    }

    fn install(root: &Path, remote: &str, key: &str, program: &str) -> Gate {
        let gitdir = root.join(".git");
        let started = gitdir.join(format!("{key}-started"));
        let open = gitdir.join(format!("{key}-open"));
        let script = gitdir.join(format!("{key}-gate.sh"));
        fs::write(
            &script,
            format!(
                ": > '{s}'\nwhile [ ! -e '{o}' ] && [ -e '{s}' ]; do sleep 0.05; done\nexec {program} \"$@\"\n",
                s = started.display(),
                o = open.display()
            ),
        )
        .unwrap();
        git(
            root,
            &[
                "config",
                &format!("remote.{remote}.{key}"),
                &format!("sh '{}'", script.display()),
            ],
        );
        Gate { started, open }
    }

    pub fn open(&self) {
        fs::write(&self.open, "").unwrap();
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        let _ = fs::write(&self.open, "");
    }
}

/// Opens a workspace on `root` with the graph enabled; `tweak` adjusts the
/// app state first.
pub fn open_with(
    cx: &mut TestAppContext,
    dir: TempDir,
    root: PathBuf,
    tweak: impl FnOnce(&mut AppState),
) -> Fixture {
    open_sized_with(cx, dir, root, (1400., 900.), tweak)
}

/// [`open_with`] in a `width` × `height` window.
pub fn open_sized_with(
    cx: &mut TestAppContext,
    dir: TempDir,
    root: PathBuf,
    (width, height): (f32, f32),
    tweak: impl FnOnce(&mut AppState),
) -> Fixture {
    let start = wire(&root);
    let watcher = ManualWatcher::default();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.settings.new_tab_home = false;
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.settings.enable_git_graph = true;
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        tweak(&mut state);
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(width), px(height)),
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

pub fn open(cx: &mut TestAppContext, dir: TempDir, root: PathBuf) -> Fixture {
    open_with(cx, dir, root, |_| {})
}

pub fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    super::settle(cx, fx.handle, 4);
}

/// Runs the scheduler and draws without waiting for platform work: for
/// states that last while a network operation is held open.
pub fn pump(cx: &mut TestAppContext, fx: &Fixture) {
    cx.executor().allow_parking();
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
            .unwrap();
    }
}

/// Pumps until `done` holds, for up to 20 s of real time.
pub fn pump_until(
    cx: &mut TestAppContext,
    fx: &Fixture,
    what: &str,
    mut done: impl FnMut(&mut TestAppContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        pump(cx, fx);
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run::keys(id));
    settle(cx, fx);
}

/// Shows the graph of the active pane.
pub fn show_graph(cx: &mut TestAppContext, fx: &Fixture) {
    run(cx, fx, CommandId::GitShowGraph);
    assert!(exists(cx, fx, "git-graph"), "graph shown");
}

pub fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn id_of(id: &str) -> ElementId {
    ElementId::from(SharedString::from(id.to_string()))
}

/// Clicks without settling (the click may start held platform work).
pub fn click_now(cx: &mut TestAppContext, fx: &Fixture, id: &str) {
    let id = id_of(id);
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
}

pub fn click(cx: &mut TestAppContext, fx: &Fixture, id: &str) {
    click_now(cx, fx, id);
    settle(cx, fx);
}

/// Right-clicks without settling.
pub fn right_click_now(cx: &mut TestAppContext, fx: &Fixture, id: &str) {
    let id = id_of(id);
    cx.update_window(fx.handle, |_, w, cx| w.right_click(id, cx))
        .unwrap();
}

pub fn right_click(cx: &mut TestAppContext, fx: &Fixture, id: &str) {
    right_click_now(cx, fx, id);
    settle(cx, fx);
}

pub fn exists(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> bool {
    let id = id.to_string();
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).is_some())
        .unwrap()
}

pub fn bounds(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Bounds<gpui_kit::Pixels> {
    let id = id.to_string();
    cx.update_window(fx.handle, |_, w, _| {
        w.try_find(id.clone())
            .unwrap_or_else(|| panic!("{id} painted"))
            .bounds()
    })
    .unwrap()
}

/// Texts painted inside the element with id `id`.
pub fn texts_in(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Vec<String> {
    let want = id_of(id);
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

/// The open popup menu's item labels, in order.
pub fn menu_labels(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    texts_in(cx, fx, "popup-menu")
}

/// Clicks the open popup menu's item labelled `label` without settling.
pub fn pick_menu_now(cx: &mut TestAppContext, fx: &Fixture, label: &str) {
    let menu = id_of("popup-menu");
    let index = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|t| t.text() == label && t.path().contains(&menu))
                .and_then(|t| {
                    let at = t.path().iter().position(|e| *e == menu)?;
                    t.path().get(at + 1).cloned()
                })
        })
        .unwrap()
        .unwrap_or_else(|| panic!("menu item {label:?} in {:?}", menu_labels(cx, fx)));
    cx.update_window(fx.handle, |_, w, cx| {
        w.within("popup-menu").click(index, cx)
    })
    .unwrap();
}

pub fn pick_menu(cx: &mut TestAppContext, fx: &Fixture, label: &str) {
    pick_menu_now(cx, fx, label);
    settle(cx, fx);
}

pub fn graph(cx: &mut TestAppContext, fx: &Fixture) -> Entity<GitGraphView> {
    fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).graph().expect("graph shown")
    })
}

pub fn row(oid: &str) -> String {
    format!("graph-row-{oid}")
}

pub type Toasts = Rc<std::cell::RefCell<Vec<(ToastKind, String)>>>;

/// Records the toasts the active pane raises from now on.
pub fn record_toasts(cx: &mut TestAppContext, fx: &Fixture) -> Toasts {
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

pub fn has_toast(toasts: &Toasts, kind: ToastKind, msg: &str) -> bool {
    toasts.borrow().iter().any(|(k, m)| *k == kind && m == msg)
}

/// `git-graph-detail-layout.spec.ts`'s `expectExpansionAligned`, the
/// largest error in window pixels: the open expansion `detail` starts at
/// `expanded`'s row bottom, the next row starts its 6px (zoomed) bottom
/// margin below it, and every painted row's lanes cell (where its vertex
/// sits) is centred on the row. `oids` are the rows to look at.
pub fn expansion_misalignment(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    expanded: &str,
    detail: &str,
    oids: &[&str],
    zoom: f32,
) -> f32 {
    let find = |cx: &mut TestAppContext, id: String| {
        cx.update_window(handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
            .unwrap()
    };
    let row_b = find(cx, row(expanded)).expect("expanded row painted");
    let det = find(cx, detail.to_string()).expect("expansion painted");
    let mut rows: Vec<(f32, f32)> = Vec::new();
    let mut worst = 0f32;
    for oid in oids {
        let Some(r) = find(cx, row(oid)) else {
            continue;
        };
        let lanes = find(cx, format!("graph-lanes-{oid}")).expect("lanes cell painted");
        let centre = |b: Bounds<gpui_kit::Pixels>| f32::from(b.origin.y + b.size.height / 2.);
        worst = worst.max((centre(r) - centre(lanes)).abs());
        rows.push((f32::from(r.top()), f32::from(r.bottom())));
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let next = rows
        .iter()
        .find(|(top, _)| *top > f32::from(row_b.top()) + 1.)
        .expect("a row below the expansion");
    worst
        .max((f32::from(row_b.bottom()) - f32::from(det.top())).abs())
        .max((f32::from(det.bottom()) + 6. * zoom - next.0).abs())
}

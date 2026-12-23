//! `git.openIssues` ("Git: Open Issues in Browser", #1055), headless.
//! Mirrors `e2e/git-open-issues.spec.ts` against REAL temp repositories: the
//! command opens the GitHub issues page of the selected remote through the
//! recording `AppState::url_opener`; nothing is opened in a browser.

use crate::common;

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;

use explorer_gpui::domain::commands::{available, Availability, CommandId};
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::pane::{PaneEvent, ToastKind};
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext,
    WindowBounds, WindowOptions,
};
use tempfile::TempDir;

type Opened = Rc<RefCell<Vec<String>>>;
type Toasts = Rc<RefCell<Vec<(ToastKind, String)>>>;

struct Fixture {
    _dir: TempDir,
    handle: AnyWindowHandle,
    opened: Opened,
    toasts: Toasts,
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["-c", "init.defaultBranch=main"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
}

/// A repository whose remotes are `(name, url)`; `sub` is the folder shown.
fn open(cx: &mut TestAppContext, remotes: &[(&str, &str)], init: bool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root: PathBuf = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let shown = root.join("sub");
    fs::create_dir(&shown).unwrap();
    fs::write(shown.join("x.txt"), "x").unwrap();
    if init {
        git(&root, &["init", "-q"]);
        for (name, url) in remotes {
            git(&root, &["remote", "add", name, url]);
        }
    }
    let start = explorer_gpui::domain::wire::to_wire(&shown);
    let opened: Opened = Rc::default();
    let sink = opened.clone();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        state.url_opener = Rc::new(move |url, _| {
            sink.borrow_mut().push(url.to_string());
            Ok(())
        });
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1400.), px(900.)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, move |w, cx| {
            cx.new(|cx| WorkspaceView::new(start, w, cx))
        })
        .expect("window")
    });
    let toasts: Toasts = Rc::default();
    let pane = ws.read_with(cx, |ws: &WorkspaceView, _| ws.active_pane());
    let sink = toasts.clone();
    cx.update(|cx| {
        cx.subscribe(&pane, move |_, ev: &PaneEvent, _| {
            if let PaneEvent::Toast(kind, msg) = ev {
                sink.borrow_mut().push((*kind, msg.clone()));
            }
        })
        .detach()
    });
    let _: Entity<WorkspaceView> = ws;
    let fx = Fixture {
        _dir: dir,
        handle,
        opened,
        toasts,
    };
    common::settle(cx, fx.handle, 4);
    fx
}

fn run(cx: &mut TestAppContext, fx: &Fixture) {
    cx.dispatch_action(fx.handle, Run::keys(CommandId::GitOpenIssues));
    common::settle(cx, fx.handle, 4);
}

const NO_REMOTE: &str = "No GitHub remote found for this folder";

#[gpui_kit::test]
fn opens_the_repos_github_issues_page(cx: &mut TestAppContext) {
    let fx = open(cx, &[("origin", "git@github.com:acme/widgets.git")], true);
    run(cx, &fx);
    assert_eq!(
        *fx.opened.borrow(),
        ["https://github.com/acme/widgets/issues"]
    );
    assert!(fx.toasts.borrow().is_empty());
}

#[gpui_kit::test]
fn origin_wins_over_other_remotes(cx: &mut TestAppContext) {
    let fx = open(
        cx,
        &[
            ("fork", "https://github.com/me/widgets.git"),
            ("origin", "https://github.com/acme/widgets"),
        ],
        true,
    );
    run(cx, &fx);
    assert_eq!(
        *fx.opened.borrow(),
        ["https://github.com/acme/widgets/issues"]
    );
}

#[gpui_kit::test]
fn a_non_github_remote_toasts_and_opens_nothing(cx: &mut TestAppContext) {
    let fx = open(
        cx,
        &[("origin", "https://gitlab.com/acme/widgets.git")],
        true,
    );
    run(cx, &fx);
    assert!(fx.opened.borrow().is_empty());
    assert_eq!(
        *fx.toasts.borrow(),
        [(ToastKind::Info, NO_REMOTE.to_string())]
    );
}

#[gpui_kit::test]
fn a_repo_without_remotes_toasts_and_opens_nothing(cx: &mut TestAppContext) {
    let fx = open(cx, &[], true);
    run(cx, &fx);
    assert!(fx.opened.borrow().is_empty());
    assert_eq!(
        *fx.toasts.borrow(),
        [(ToastKind::Info, NO_REMOTE.to_string())]
    );
}

#[gpui_kit::test]
fn outside_a_repository_toasts_and_opens_nothing(cx: &mut TestAppContext) {
    let fx = open(cx, &[], false);
    run(cx, &fx);
    assert!(fx.opened.borrow().is_empty());
    assert_eq!(
        *fx.toasts.borrow(),
        [(ToastKind::Info, NO_REMOTE.to_string())]
    );
}

/// The WebView's `when` is only "a pane exists": the command is listed
/// whatever the repository, and explains itself when run.
#[test]
fn the_command_is_always_available() {
    assert!(available(CommandId::GitOpenIssues, Availability::default()));
}

//! What a copy or move keeps, asks and reports (#2485), against the real
//! platform: Replace sends the old item to the trash and one Undo brings it
//! back, folders merge, both can be kept, a failure stays listed until it is
//! dismissed and can be retried, and a queued transfer shows as waiting.
//!
//! Linux only, like `history.rs`: elsewhere the platform trashes through the
//! OS, which a private `XDG_DATA_HOME` does not redirect.
#![cfg(target_os = "linux")]

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::model::mutations::TransferMode;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::app_state::{AppState, BlockingPool};
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Point, TestAppContext,
    VisualTestContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

use common::layout::{self, Axis, Rect, Role};

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

/// root/{from/, to/}, showing root.
fn fixture(cx: &mut TestAppContext) -> Fixture {
    let dir = tempfile::Builder::new()
        .prefix("transfers")
        .tempdir()
        .unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("from")).unwrap();
    fs::create_dir(root.join("to")).unwrap();
    cx.executor().allow_parking();
    let start = common::wire(&root);
    cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
    });
    let (handle, ws) = cx.update(|cx| {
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
    };
    settle(cx, &fx);
    fx
}

impl Fixture {
    fn from(&self, name: &str) -> PathBuf {
        self.root.join("from").join(name)
    }

    fn to(&self, name: &str) -> PathBuf {
        self.root.join("to").join(name)
    }
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

/// Copies or moves `names` from `from/` into `to/`, up to its first prompt.
fn transfer(cx: &mut TestAppContext, fx: &Fixture, names: &[&str], mode: TransferMode) {
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let sources = names.iter().map(|n| fx.from(n)).collect();
    let dest = fx.root.join("to");
    cx.update_window(fx.handle, |_, w, cx| {
        pane.update(cx, |p, cx| p.transfer(sources, dest, mode, w, cx))
    })
    .unwrap();
    settle(cx, fx);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn press(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    settle(cx, fx);
}

fn shown(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).is_some())
        .unwrap()
}

fn texts_in(cx: &mut TestAppContext, fx: &Fixture, scope: impl Into<ElementId>) -> Vec<String> {
    let scope = scope.into();
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&scope))
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn wait(cx: &mut TestAppContext, fx: &Fixture, seconds: u64) {
    cx.executor().advance_clock(Duration::from_secs(seconds));
    settle(cx, fx);
}

// ── Replace ──────────────────────────────────────────────────────────────

/// Replacing a file, by copy and by move, sends the old one to the trash,
/// and one Undo puts everything back.
#[gpui_kit::test]
fn a_replaced_file_goes_to_the_trash_and_one_undo_restores_it(cx: &mut TestAppContext) {
    for mode in [TransferMode::Copy, TransferMode::Move] {
        let fx = fixture(cx);
        fs::write(fx.from("a.txt"), "new").unwrap();
        fs::write(fx.to("a.txt"), "old").unwrap();
        transfer(cx, &fx, &["a.txt"], mode);
        press(cx, &fx, "conflict-replace");
        assert_eq!(read(&fx.to("a.txt")), "new");
        common::sandbox::assert_trashed_privately(&fx.root);

        keys(cx, &fx, "ctrl-z");
        assert_eq!(read(&fx.to("a.txt")), "old", "{mode:?}: Undo restored it");
        assert_eq!(read(&fx.from("a.txt")), "new", "{mode:?}");

        keys(cx, &fx, "ctrl-y");
        assert_eq!(read(&fx.to("a.txt")), "new", "{mode:?}: Redo replaced it");
        assert_eq!(fx.from("a.txt").exists(), mode == TransferMode::Copy);
        keys(cx, &fx, "ctrl-z");
        assert_eq!(read(&fx.to("a.txt")), "old", "{mode:?}: and Undo again");
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
        cx.run_until_parked();
    }
}

/// Two folders of one name: the prompt says so and offers Merge, which adds
/// to the folder already there and asks about the file in both.
#[gpui_kit::test]
fn merging_a_folder_adds_to_it_and_one_undo_takes_it_back(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for (path, text) in [
        (fx.from("album/new.txt"), "new"),
        (fx.from("album/both.txt"), "incoming"),
        (fx.to("album/old.txt"), "old"),
        (fx.to("album/both.txt"), "existing"),
    ] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    transfer(cx, &fx, &["album"], TransferMode::Move);
    let asked = texts_in(cx, &fx, "conflict-dialog");
    assert_eq!(
        asked[..2],
        ["Folder already exists", "album already exists in to."]
    );
    press(cx, &fx, "conflict-merge");
    let asked = texts_in(cx, &fx, "conflict-dialog");
    assert_eq!(
        asked[..2],
        ["File already exists", "both.txt already exists in album."]
    );
    press(cx, &fx, "conflict-replace");
    assert_eq!(read(&fx.to("album/old.txt")), "old", "kept");
    assert_eq!(read(&fx.to("album/new.txt")), "new");
    assert_eq!(read(&fx.to("album/both.txt")), "incoming");
    assert!(!fx.from("album").exists(), "all of it moved");

    keys(cx, &fx, "ctrl-z");
    assert_eq!(read(&fx.from("album/new.txt")), "new");
    assert_eq!(read(&fx.from("album/both.txt")), "incoming");
    assert_eq!(read(&fx.to("album/both.txt")), "existing");
    assert_eq!(read(&fx.to("album/old.txt")), "old");
    assert!(!fx.to("album/new.txt").exists());
}

#[gpui_kit::test]
fn keeping_both_leaves_the_existing_file_alone(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.from("a.txt"), "new").unwrap();
    fs::write(fx.to("a.txt"), "old").unwrap();
    transfer(cx, &fx, &["a.txt"], TransferMode::Move);
    press(cx, &fx, "conflict-keep-both");
    assert_eq!(read(&fx.to("a.txt")), "old");
    assert_eq!(read(&fx.to("a - Copy.txt")), "new");
    assert!(!fx.from("a.txt").exists());
}

// ── Failures ─────────────────────────────────────────────────────────────

/// A transfer with failures ends in a result that stays until dismissed and
/// names every item that failed.
#[gpui_kit::test]
fn failures_stay_listed_until_dismissed(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.from("good.txt"), "good").unwrap();
    // Two sources that no longer exist when the copy starts.
    transfer(
        cx,
        &fx,
        &["good.txt", "gone-1.txt", "gone-2.txt"],
        TransferMode::Copy,
    );
    assert_eq!(read(&fx.to("good.txt")), "good");
    wait(cx, &fx, 60);
    let listed = texts_in(cx, &fx, "jobs-panel");
    for want in ["1 copied, 2 failed", "gone-1.txt", "gone-2.txt"] {
        assert!(listed.iter().any(|t| t == want), "{want:?} in {listed:?}");
    }
    press(cx, &fx, ("job-row-dismiss", 0usize));
    assert!(!shown(cx, &fx, "jobs-panel"), "dismissed");
}

/// Retry runs the failed items again, and only those.
#[gpui_kit::test]
fn retry_runs_what_failed_again(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.from("good.txt"), "good").unwrap();
    transfer(cx, &fx, &["good.txt", "late.txt"], TransferMode::Copy);
    fs::write(fx.from("late.txt"), "late").unwrap();
    press(cx, &fx, ("job-row-retry", 0usize));
    assert_eq!(read(&fx.to("late.txt")), "late");
    wait(cx, &fx, 3);
    assert!(!shown(cx, &fx, "jobs-panel"), "nothing failed any more");
    assert!(!shown(cx, &fx, "conflict-dialog"), "good.txt was left out");
}

/// The failed row stays inside the panel and its lines apart at every width
/// and zoom, whatever the names' length.
#[gpui_kit::test]
fn a_failed_transfers_items_fit_the_panel(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let long = "a-file-with-a-very-long-unbroken-name-".repeat(5);
    transfer(cx, &fx, &["gone.txt", &long, "x"], TransferMode::Move);
    for zoom in [50u32, 100, 150] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = f64::from(zoom)));
        for width in [360.0f32, 900., 1920.] {
            VisualTestContext::from_window(fx.handle, cx)
                .simulate_resize(size(px(width), px(900.)));
            settle(cx, &fx);
            let surface = cx
                .update_window(fx.handle, |_, w, _| {
                    let content = Rect::new(0., 0., width, 900.);
                    let list = "jobs-panel-list";
                    layout::collect(w, "failed", &[list], content, Axis::Y, |id| match id {
                        "jobs-panel-list" | "job-row-0" => Some(Role::Container),
                        id if id.starts_with("job-row-failed-name")
                            || id.starts_with("job-row-failed-reason")
                            || id == "job-row-error-0"
                            || id == "job-row-label-0" =>
                        {
                            Some(Role::Item)
                        }
                        _ => None,
                    })
                })
                .unwrap();
            layout::assert_clean(&surface, &format!("{width}px at {zoom}%"));
        }
    }
}

// ── Queued transfers ─────────────────────────────────────────────────────

/// A transfer waiting for the one ahead of it shows as waiting.
#[gpui_kit::test]
fn a_queued_transfer_shows_as_waiting(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.from("first.txt"), "new").unwrap();
    fs::write(fx.to("first.txt"), "old").unwrap();
    fs::write(fx.from("second.txt"), "second").unwrap();
    // The first waits on its conflict prompt, so the second cannot start.
    transfer(cx, &fx, &["first.txt"], TransferMode::Copy);
    transfer(cx, &fx, &["second.txt"], TransferMode::Copy);
    wait(cx, &fx, 2);
    let listed = texts_in(cx, &fx, "jobs-panel");
    for want in ["first.txt", "second.txt", "Waiting"] {
        assert!(listed.iter().any(|t| t == want), "{want:?} in {listed:?}");
    }
    press(cx, &fx, "conflict-skip");
    assert_eq!(read(&fx.to("second.txt")), "second", "it ran in its turn");
}

/// Cancelling a transfer before its turn takes it off the list, and it never
/// runs.
#[gpui_kit::test]
fn a_waiting_transfer_can_be_cancelled(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.from("a.txt"), "a").unwrap();
    let ahead = cx.update(|cx| AppState::get(cx).transfers.clone());
    let turn = ahead.try_lock().expect("nothing runs yet");
    transfer(cx, &fx, &["a.txt"], TransferMode::Move);
    wait(cx, &fx, 2);
    assert!(texts_in(cx, &fx, "jobs-panel")
        .iter()
        .any(|t| t == "Waiting"));
    press(cx, &fx, ("job-row-cancel", 0usize));
    assert!(!shown(cx, &fx, "jobs-panel"));
    drop(turn);
    wait(cx, &fx, 2);
    assert_eq!(read(&fx.from("a.txt")), "a");
    assert!(!fx.to("a.txt").exists());
}

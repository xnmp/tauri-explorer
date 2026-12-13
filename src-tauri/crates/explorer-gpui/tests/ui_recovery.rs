//! File recovery (#2022 batch E) against the platform recovery runtime: a
//! replacement interrupted mid-flight (the platform's own crash seed,
//! `files::recovery::native_probe::seed`, abandons its owner after
//! publishing the copy), then listed, inspected and restored through the
//! shell's notice and dialog. Mirrors `e2e/file-recovery.spec.ts` and the
//! native `file-recovery.spec.ts`.
#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::{AppState, BlockingPool};
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext,
    WindowBounds, WindowOptions,
};

/// The seed reads its fixture folder from the environment.
static SEED: Mutex<()> = Mutex::new(());

struct Fixture {
    _dir: tempfile::TempDir,
    target: PathBuf,
    handle: AnyWindowHandle,
    _ws: Entity<WorkspaceView>,
}

fn fixture(cx: &mut TestAppContext) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    let state = AppState::new(None);
    {
        let _seed = SEED.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("TAURI_E2E_FILE_RECOVERY_DIR", &root);
        let storage = state.recovery_storage.clone();
        explorer_platform::files::recovery::native_probe::seed(move || Ok(storage))
            .expect("seed an interrupted replacement");
    }
    let target = root.join("replacement/target.txt");
    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        "native copied payload\n",
        "the interrupted replacement left the copy in place"
    );
    cx.executor().allow_parking();
    let start = explorer_gpui::domain::wire::to_wire(&root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = state;
        state.blocking = BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1200.), px(800.)),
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
        target,
        handle,
        _ws: ws,
    };
    settle(cx, &fx);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn texts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<gpui_kit::ElementId>) {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    settle(cx, fx);
}

fn shown(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<gpui_kit::ElementId>) -> bool {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).is_some())
        .unwrap()
}

/// TEXT-O1: `FileRecoveryNotice.svelte` is a `<button>`, so the UA
/// stylesheet's `letter-spacing: normal` applies, not the body's -0.01em.
#[gpui_kit::test]
fn the_recovery_notice_text_has_form_control_tracking(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let (painted, webkit) =
        common::form_control_text_widths(cx, fx.handle, |t| t == "1 to recover");
    assert!(
        (painted - webkit).abs() < 0.01,
        "TEXT-O1 recovery notice: {painted} vs WebKit's {webkit}"
    );
}

/// The interrupted replacement is offered from the status bar; Inspect
/// shows what is retained, and Restore puts the original back on disk.
#[gpui_kit::test]
fn an_interrupted_replacement_is_listed_inspected_and_restored(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let target = explorer_gpui::domain::wire::to_wire(&fx.target);
    assert!(
        texts(cx, &fx).iter().any(|t| t == "1 to recover"),
        "the notice counts the record: {:?}",
        texts(cx, &fx)
    );
    click(cx, &fx, "file-recovery-notice");
    let listed = texts(cx, &fx);
    assert!(listed.iter().any(|t| t == "File recovery"), "{listed:?}");
    assert!(
        listed.contains(&target),
        "the record names the target: {listed:?}"
    );

    click(cx, &fx, ("recovery-inspect", 0usize));
    let inspected = texts(cx, &fx);
    assert!(
        inspected
            .iter()
            .any(|t| t == &format!("Original: {target}")),
        "{inspected:?}"
    );
    assert!(
        inspected
            .iter()
            .any(|t| t.contains(".tauri-explorer-recovery-")),
        "the retained artifact is named: {inspected:?}"
    );
    assert!(
        shown(cx, &fx, ("recovery-restore", 0usize)),
        "Restore is offered"
    );

    click(cx, &fx, ("recovery-restore", 0usize));
    assert_eq!(
        fs::read_to_string(&fx.target).unwrap(),
        "native original payload\n",
        "restore put the original back"
    );
    assert!(
        !shown(cx, &fx, ("recovery-restore", 0usize)),
        "nothing left to restore"
    );
}

/// The palette's "File Recovery" opens the dialog; Escape closes it.
#[gpui_kit::test]
fn the_palette_command_opens_file_recovery(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.dispatch_action(fx.handle, Run::keys(CommandId::FileRecovery));
    settle(cx, &fx);
    assert!(shown(cx, &fx, "file-recovery"));
    cx.simulate_keystrokes(fx.handle, "escape");
    settle(cx, &fx);
    assert!(!shown(cx, &fx, "file-recovery"));
}

/// RN-7 (`keyboard-traversal.spec.ts`): the status bar's recovery notice
/// (`FileRecoveryNotice.svelte`, a `<button>`) is the window's last Tab
/// stop, drawing its ring; Enter opens File recovery.
#[gpui_kit::test]
fn the_recovery_notice_is_a_tab_stop_that_enter_opens(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    cx.simulate_keystrokes(fx.handle, "down");
    settle(cx, &fx);
    let ringed = |cx: &mut TestAppContext| {
        cx.update_window(fx.handle, |_, w, _| {
            w.within("file-recovery-notice")
                .try_find("control-ring")
                .is_some()
        })
        .unwrap()
    };
    // Backwards from the list: past the title bar's first stop, the
    // window's order wraps round to the status bar.
    let mut reached = false;
    for _ in 0..80 {
        cx.simulate_keystrokes(fx.handle, "shift-tab");
        settle(cx, &fx);
        if ringed(cx) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Shift+Tab reaches the notice, drawing its ring");
    cx.simulate_keystrokes(fx.handle, "tab");
    settle(cx, &fx);
    assert!(
        cx.update_window(fx.handle, |_, w, _| w.try_find(("tab", 0usize)).is_some())
            .unwrap()
            && !ringed(cx),
        "the notice is the last stop: Tab wraps on"
    );
    cx.simulate_keystrokes(fx.handle, "shift-tab");
    settle(cx, &fx);
    assert!(ringed(cx));
    cx.simulate_keystrokes(fx.handle, "enter");
    settle(cx, &fx);
    assert!(
        texts(cx, &fx).iter().any(|t| t == "File recovery"),
        "Enter opens File recovery"
    );
}

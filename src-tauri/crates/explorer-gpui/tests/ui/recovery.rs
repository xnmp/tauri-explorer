//! File recovery (#2022 batch E) against the platform recovery runtime: a
//! replacement interrupted mid-flight (the platform's own crash seed,
//! `files::recovery::native_probe::seed`, abandons its owner after
//! publishing the copy), then listed, inspected and restored through the
//! shell's notice and dialog. Mirrors `e2e/file-recovery.spec.ts` and the
//! native `file-recovery.spec.ts`.
#![cfg(target_os = "linux")]

use crate::common;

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
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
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

    // #2285: how much of the budget the retained files use, and each one's
    // size.
    assert!(shown(cx, &fx, "recovery-storage-meter"));
    assert!(
        listed
            .iter()
            .any(|t| t.contains(" \u{b7} 1 of ") && t.ends_with(" records")),
        "{listed:?}"
    );
    assert!(
        listed.iter().any(|t| t.starts_with("Retained: ")),
        "{listed:?}"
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

fn bounds(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Bounds<gpui_kit::Pixels> {
    let id = id.to_string();
    cx.update_window(fx.handle, |_, w, _| w.find(id).bounds())
        .unwrap()
}

/// Whether the keyboard ring is on the status notice, the sign that focus
/// returned to it.
fn notice_ringed(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    cx.update_window(fx.handle, |_, w, _| {
        w.within("file-recovery-notice")
            .try_find("control-ring")
            .is_some()
    })
    .unwrap()
}

/// The recovery dialog holds the window's focus.
fn dialog_focused(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    use gpui_kit::Focusable as _;
    cx.update_window(fx.handle, |_, w, cx| {
        fx._ws.read(cx).overlay().is_some_and(|o| match o {
            explorer_gpui::ui::workspace::Overlay::Recovery(v) => {
                v.read(cx).focus_handle(cx).contains_focused(w, cx)
            }
            _ => false,
        })
    })
    .unwrap()
}

/// `file-recovery.spec.ts` "recovery inspection and restore preserve outcome
/// and keyboard focus at {320, 768, 1024, 1440}px": the dialog stays inside
/// the window, Restore settles into the restored message, focus stays in the
/// dialog through Inspect and Restore, and Escape hands it back to the
/// notice that opened it.
#[gpui_kit::test]
fn restore_keeps_focus_and_the_dialog_inside_the_window_at_every_width(cx: &mut TestAppContext) {
    for width in [320., 768., 1024., 1440.] {
        let fx = fixture(cx);
        let vcx = &mut gpui_kit::VisualTestContext::from_window(fx.handle, cx);
        vcx.simulate_resize(size(px(width), px(900.)));
        settle(cx, &fx);
        // Open it from the keyboard so Escape has a notice to return to.
        cx.update_window(fx.handle, |_, w, _| w.activate_window())
            .unwrap();
        let mut reached = false;
        for _ in 0..80 {
            cx.simulate_keystrokes(fx.handle, "shift-tab");
            settle(cx, &fx);
            if notice_ringed(cx, &fx) {
                reached = true;
                break;
            }
        }
        assert!(reached, "{width}px: Shift+Tab reaches the notice");
        cx.simulate_keystrokes(fx.handle, "enter");
        settle(cx, &fx);
        assert!(shown(cx, &fx, "file-recovery"), "{width}px: opened");
        assert!(dialog_focused(cx, &fx), "{width}px: focus is in the dialog");

        click(cx, &fx, ("recovery-inspect", 0usize));
        assert!(dialog_focused(cx, &fx), "{width}px: Inspect keeps focus");
        click(cx, &fx, ("recovery-restore", 0usize));
        assert_eq!(
            fs::read_to_string(&fx.target).unwrap(),
            "native original payload\n",
            "{width}px: restored"
        );
        assert!(!shown(cx, &fx, ("recovery-restore", 0usize)));
        assert!(dialog_focused(cx, &fx), "{width}px: Restore keeps focus");
        let card = bounds(cx, &fx, "file-recovery");
        assert!(
            card.left() >= px(0.) && card.right() <= px(width) + px(1.),
            "{width}px: the dialog {card:?} is inside the window"
        );

        cx.simulate_keystrokes(fx.handle, "escape");
        settle(cx, &fx);
        assert!(!shown(cx, &fx, "file-recovery"), "{width}px: closed");
        assert!(
            notice_ringed(cx, &fx),
            "{width}px: Escape returns focus to the notice that opened it"
        );
    }
}

/// `file-recovery.spec.ts` "a delayed action keeps focus safe and cannot
/// steal it from a reopened dialog": Restore is clicked, the dialog closed
/// and reopened before the action finishes; when it does, the reopened
/// dialog still holds focus and shows the outcome.
#[gpui_kit::test]
fn a_delayed_restore_cannot_steal_focus_from_a_reopened_dialog(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    click(cx, &fx, "file-recovery-notice");
    click(cx, &fx, ("recovery-inspect", 0usize));
    // Updates flush effects but never run the executor: the restore is
    // still pending while the dialog closes and reopens.
    cx.update_window(fx.handle, |_, w, cx| {
        w.click(("recovery-restore", 0usize), cx)
    })
    .unwrap();
    cx.update_window(fx.handle, |_, w, cx| w.press("escape", cx))
        .unwrap();
    assert!(!shown(cx, &fx, "file-recovery"), "closed mid-action");
    cx.update_window(fx.handle, |_, w, cx| w.click("file-recovery-notice", cx))
        .unwrap();
    assert!(shown(cx, &fx, "file-recovery"), "reopened mid-action");
    assert!(dialog_focused(cx, &fx), "the reopened dialog has focus");
    settle(cx, &fx);
    assert_eq!(
        fs::read_to_string(&fx.target).unwrap(),
        "native original payload\n",
        "the action finished"
    );
    assert!(!shown(cx, &fx, ("recovery-restore", 0usize)));
    assert!(
        dialog_focused(cx, &fx),
        "finishing did not move focus out of the reopened dialog"
    );
}

/// `file-recovery.spec.ts` "recovery remains visible and reachable with the
/// status bar hidden": the notice moves into its own strip under the content
/// and still opens an inspectable dialog.
#[gpui_kit::test]
fn recovery_stays_reachable_with_the_status_bar_hidden(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_status_bar = false));
    settle(cx, &fx);
    assert!(!shown(cx, &fx, "status-bar"), "the status bar is hidden");
    assert!(shown(cx, &fx, "file-recovery-notice"), "the notice remains");
    let notice = bounds(cx, &fx, "file-recovery-notice");
    let window = cx
        .update_window(fx.handle, |_, w, _| w.viewport_size())
        .unwrap();
    assert!(
        notice.bottom() <= window.height && notice.right() <= window.width,
        "the notice {notice:?} is inside the window {window:?}"
    );
    assert!(
        notice.top() > window.height - px(60.),
        "the notice sits in a strip at the bottom: {notice:?}"
    );
    click(cx, &fx, "file-recovery-notice");
    assert!(shown(cx, &fx, "file-recovery"));
    click(cx, &fx, ("recovery-inspect", 0usize));
    assert!(shown(cx, &fx, ("recovery-restore", 0usize)));
}

/// `file-recovery.spec.ts` "recovery notice opens actionable inspection from
/// {details, list, tiles} view".
#[gpui_kit::test]
fn the_notice_opens_actionable_inspection_from_every_view_mode(cx: &mut TestAppContext) {
    for mode in ["details", "list", "tiles"] {
        let fx = fixture(cx);
        cx.update(|cx| AppState::update_settings(cx, |s| s.view_mode = mode.into()));
        settle(cx, &fx);
        click(cx, &fx, "file-recovery-notice");
        assert!(shown(cx, &fx, "file-recovery"), "{mode}: opened");
        click(cx, &fx, ("recovery-inspect", 0usize));
        assert!(
            shown(cx, &fx, ("recovery-restore", 0usize)),
            "{mode}: Restore is offered"
        );
    }
}

/// LN:move-retirement + prereq #8 (`e2e-tauri/specs/move-retirement.spec.ts`):
/// with `--features durable-recovery`, a cross-volume replacing move publishes
/// a durable recovery record with two retained roots (parked source + displaced
/// target); Reclaim measures without deleting user data, editing the published
/// destination refuses Restore and offers Discard, and Discard removes both
/// retained roots while preserving the user's edit.
#[cfg(feature = "durable-recovery")]
#[gpui_kit::test]
fn cross_volume_durable_move_retirement_and_edited_discard(cx: &mut TestAppContext) {
    use std::os::unix::fs::MetadataExt as _;

    let src_dir = tempfile::tempdir().unwrap();
    let src_root = explorer_gpui::domain::wire::canonicalize(src_dir.path()).unwrap();
    let Ok(dst_dir) = tempfile::tempdir_in("/dev/shm") else {
        eprintln!("skipped: no /dev/shm");
        return;
    };
    let dst_root = explorer_gpui::domain::wire::canonicalize(dst_dir.path()).unwrap();
    if fs::metadata(&src_root).unwrap().dev() == fs::metadata(&dst_root).unwrap().dev() {
        eprintln!("skipped: /dev/shm is on the same filesystem");
        return;
    }

    let source = src_root.join("photo.txt");
    let target = dst_root.join("photo.txt");
    fs::write(&source, "published move bytes\n").unwrap();
    fs::write(&target, "displaced original bytes\n").unwrap();

    cx.executor().allow_parking();
    let start = explorer_gpui::domain::wire::to_wire(&src_root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1200.), px(900.)),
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
        _dir: src_dir,
        target: target.clone(),
        handle,
        _ws: ws.clone(),
    };
    settle(cx, &fx);

    let pane = ws.read_with(cx, |ws, _| ws.active_pane());
    cx.update_window(fx.handle, |_, w, cx| {
        pane.update(cx, |p, cx| {
            p.transfer(
                vec![source.clone()],
                dst_root.clone(),
                explorer_gpui::model::mutations::TransferMode::Move,
                w,
                cx,
            )
        })
    })
    .unwrap();
    settle(cx, &fx);
    assert!(
        shown(cx, &fx, "conflict-replace"),
        "existing target prompts before replacing"
    );
    click(cx, &fx, "conflict-replace");
    // Wait for background transfer + recovery subscription snapshot.
    for _ in 0..20 {
        settle(cx, &fx);
        if !source.exists() && shown(cx, &fx, "file-recovery-notice") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(!source.exists(), "completed move removes public source");
    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        "published move bytes\n"
    );

    let recovery_roots = |dir: &Path| -> Vec<PathBuf> {
        fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(".tauri-explorer-recovery-"))
            })
            .collect()
    };
    let retained: Vec<PathBuf> = recovery_roots(&src_root)
        .into_iter()
        .chain(recovery_roots(&dst_root))
        .collect();
    assert_eq!(
        retained.len(),
        2,
        "both parked source and displaced target retained: {retained:?}"
    );

    // Edit the published destination: Undo/Restore must not overwrite user edits.
    fs::write(&target, "external changed publication\n").unwrap();

    click(cx, &fx, "file-recovery-notice");
    assert!(shown(cx, &fx, "file-recovery"));
    click(cx, &fx, ("recovery-inspect", 0usize));
    let inspected = texts(cx, &fx);
    assert!(
        inspected
            .iter()
            .any(|t| t.contains("changed after the move")),
        "inspection explains edited destination refusal: {inspected:?}"
    );
    assert!(
        !shown(cx, &fx, ("recovery-restore", 0usize)),
        "Restore must not be offered for an edited destination"
    );
    assert!(
        shown(cx, &fx, ("recovery-discard", 0usize)),
        "Discard is offered"
    );

    // Reclaim measures without deleting retained originals.
    click(cx, &fx, "recovery-reclaim");
    for root in &retained {
        assert!(root.exists(), "reclaim preserves retained root {root:?}");
    }

    // Explicit Discard removes both retained roots while keeping the edit.
    click(cx, &fx, ("recovery-inspect", 0usize));
    click(cx, &fx, ("recovery-discard", 0usize));
    assert!(
        texts(cx, &fx).iter().any(|t| t.contains(
            "Files at their visible locations, including any you changed since, are kept as they are."
        )),
        "discard confirmation explains user edits are kept"
    );
    click(cx, &fx, "recovery-confirm");
    for _ in 0..20 {
        settle(cx, &fx);
        if retained.iter().all(|r| !r.exists()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    for root in &retained {
        assert!(!root.exists(), "discard removes retained root {root:?}");
    }
    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        "external changed publication\n",
        "discard preserves the user's edited file"
    );
    assert!(
        texts(cx, &fx)
            .iter()
            .any(|t| t == "No file recovery actions are pending."),
        "dialog shows empty state after retirement"
    );
}

/// `LB:file-recovery` (`FileRecoveryDialog.svelte:96-101`): when recovery
/// discovery fails, the error panel shows a Retry button that re-runs list and
/// clears the error once discovery succeeds.
#[gpui_kit::test]
fn failed_recovery_discovery_offers_retry_button(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| {
        cx.global_mut::<AppState>().recovery.error =
            Some("Could not inspect recovery storage".into());
    });
    cx.dispatch_action(fx.handle, Run::keys(CommandId::FileRecovery));
    settle(cx, &fx);
    assert!(shown(cx, &fx, "file-recovery"));
    assert!(
        shown(cx, &fx, "recovery-retry"),
        "error panel must offer Retry"
    );
    assert!(texts(cx, &fx)
        .iter()
        .any(|t| t == "Could not inspect recovery storage"));
    click(cx, &fx, "recovery-retry");
    for _ in 0..20 {
        settle(cx, &fx);
        if cx.read(|cx| AppState::get(cx).recovery.error.is_none()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    assert!(
        cx.read(|cx| AppState::get(cx).recovery.error.is_none()),
        "Retry must clear error after successful refresh"
    );
    assert!(!shown(cx, &fx, "recovery-retry"));
}

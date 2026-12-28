//! Undo/Redo of file operations (#2022 batch E) against the real platform:
//! `explorer-platform`'s file history, receipts and transfer engine, a real
//! XDG trash under a private `XDG_DATA_HOME`, real temp dirs. Mirrors
//! `e2e/redo.spec.ts`, `e2e/multi-item-dnd-undo.spec.ts` and the native
//! `file-forward-history` / `file-history-lifetime` specs: each test asserts
//! what is on disk and what the user sees.
//!
//! Linux only: elsewhere the platform trashes through the OS, which a
//! private `XDG_DATA_HOME` does not redirect.
#![cfg(target_os = "linux")]

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::{AppState, BlockingPool};
use explorer_gpui::ui::pane::ToastKind;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext,
    WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

fn s(p: &Path) -> String {
    common::wire(p)
}

fn open_workspace(
    cx: &mut TestAppContext,
    start: String,
) -> (AnyWindowHandle, Entity<WorkspaceView>) {
    cx.update(|cx| {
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
    })
}

/// root/{alpha/, beta/, a.md, notes.txt, zeta.md}. The shared sandbox
/// (`tests/common/sandbox.rs`) keeps it on the private data home's
/// filesystem, so its trash is the private home trash.
fn fixture(cx: &mut TestAppContext) -> Fixture {
    let dir = tempfile::Builder::new().prefix("files").tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("alpha")).unwrap();
    fs::create_dir(root.join("beta")).unwrap();
    fs::write(root.join("a.md"), "a").unwrap();
    fs::write(root.join("notes.txt"), "notes").unwrap();
    fs::write(root.join("zeta.md"), "# zeta").unwrap();
    cx.executor().allow_parking();
    let start = s(&root);
    cx.update(|cx| {
        let mut state = AppState::new(None);
        state.settings.confirm_delete = true;
        state.settings.new_tab_home = false;
        state.blocking = BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
    });
    let (handle, ws) = open_workspace(cx, start);
    let fx = Fixture {
        _dir: dir,
        root,
        handle,
        ws,
    };
    settle(cx, &fx);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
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

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run::keys(id));
    settle(cx, fx);
}

fn entry_id(p: &Path) -> String {
    format!("entry-{}", s(p))
}

fn click(cx: &mut TestAppContext, fx: &Fixture, path: &Path) {
    let id = entry_id(path);
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    settle(cx, fx);
}

fn names_in(cx: &mut TestAppContext, ws: &Entity<WorkspaceView>) -> Vec<String> {
    ws.read_with(cx, |ws, cx| {
        let st = &ws.active_pane().read(cx).state;
        (0..st.len())
            .map(|i| explorer_gpui::domain::paths::basename(&st.path_at(i)).to_string())
            .collect()
    })
}

fn names(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    names_in(cx, &fx.ws)
}

fn toasts(cx: &mut TestAppContext, ws: &Entity<WorkspaceView>) -> Vec<(ToastKind, String)> {
    ws.read_with(cx, |ws, _| ws.toasts())
}

fn has_toast(
    cx: &mut TestAppContext,
    ws: &Entity<WorkspaceView>,
    kind: ToastKind,
    text: &str,
) -> bool {
    toasts(cx, ws).iter().any(|(k, m)| *k == kind && m == text)
}

fn rename(cx: &mut TestAppContext, fx: &Fixture, path: &Path, stem: &str) {
    click(cx, fx, path);
    keys(cx, fx, "f2");
    type_text(cx, fx, stem);
    press(cx, fx, "enter");
}

/// `redo.spec.ts`: Ctrl+Z reverts a rename, Ctrl+Y re-applies it, on disk
/// and in the listing, with the WebView's toasts.
#[gpui_kit::test]
fn ctrl_z_reverts_a_rename_and_ctrl_y_reapplies_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    rename(cx, &fx, &fx.root.join("notes.txt"), "renamed");
    assert!(fx.root.join("renamed.txt").is_file());

    keys(cx, &fx, "ctrl-z");
    assert!(
        fx.root.join("notes.txt").is_file(),
        "undo brought the name back"
    );
    assert!(!fx.root.join("renamed.txt").exists());
    let listed = names(cx, &fx);
    assert!(
        listed.contains(&"notes.txt".into()) && !listed.contains(&"renamed.txt".into()),
        "{listed:?}"
    );
    assert!(
        has_toast(cx, &fx.ws, ToastKind::Info, "Undo: Renamed notes.txt"),
        "{:?}",
        toasts(cx, &fx.ws)
    );

    keys(cx, &fx, "ctrl-y");
    assert!(fx.root.join("renamed.txt").is_file(), "redo re-applied it");
    assert!(!fx.root.join("notes.txt").exists());
    assert!(names(cx, &fx).contains(&"renamed.txt".into()));

    // Ctrl+Shift+Z is Redo too (`edit.redo2`).
    keys(cx, &fx, "ctrl-z");
    assert!(fx.root.join("notes.txt").is_file());
    keys(cx, &fx, "ctrl-shift-z");
    assert!(fx.root.join("renamed.txt").is_file());
}

/// `multi-item-dnd-undo.spec.ts` (#163): dropping N selected items is one
/// operation, and one Ctrl+Z puts every one back.
#[gpui_kit::test]
fn one_undo_reverts_a_multi_item_drop(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let before = names(cx, &fx);
    click(cx, &fx, &fx.root.join("a.md"));
    keys(cx, &fx, "ctrl-a");
    // The drag carries the selection; the target folder itself and the
    // other folder (which cannot hold itself) are left out or moved in.
    let (from, to) = (
        entry_id(&fx.root.join("notes.txt")),
        entry_id(&fx.root.join("alpha")),
    );
    cx.update_window(fx.handle, |_, w, cx| w.drag_to(from, to, cx))
        .unwrap();
    settle(cx, &fx);
    for moved in ["beta", "a.md", "notes.txt", "zeta.md"] {
        assert!(
            fx.root.join("alpha").join(moved).exists(),
            "{moved} moved in"
        );
        assert!(!fx.root.join(moved).exists());
    }
    assert!(
        has_toast(cx, &fx.ws, ToastKind::Info, "Moved 4 items to alpha"),
        "{:?}",
        toasts(cx, &fx.ws)
    );
    assert_eq!(names(cx, &fx), ["alpha"]);

    keys(cx, &fx, "ctrl-z");
    for moved in ["beta", "a.md", "notes.txt", "zeta.md"] {
        assert!(fx.root.join(moved).exists(), "{moved} is back");
        assert!(!fx.root.join("alpha").join(moved).exists());
    }
    assert_eq!(names(cx, &fx), before, "one undo restored the whole drop");
    assert!(
        has_toast(cx, &fx.ws, ToastKind::Info, "Undo: Move 4 items"),
        "{:?}",
        toasts(cx, &fx.ws)
    );
}

/// Delete is undoable (`efcd206ea`): Ctrl+Z restores the trashed file from
/// the trash, and Ctrl+Y trashes it again.
#[gpui_kit::test]
fn undo_restores_a_trashed_file_and_redo_trashes_it_again(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    click(cx, &fx, &fx.root.join("zeta.md"));
    keys(cx, &fx, "delete");
    if cx
        .update_window(fx.handle, |_, w, cx| {
            explorer_gpui::ui::modal::is_open(w, cx)
        })
        .unwrap()
    {
        press(cx, &fx, "enter");
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        settle(cx, &fx);
    }
    assert!(!fx.root.join("zeta.md").exists(), "trashed");

    keys(cx, &fx, "ctrl-z");
    assert_eq!(
        fs::read_to_string(fx.root.join("zeta.md")).unwrap(),
        "# zeta"
    );
    assert!(names(cx, &fx).contains(&"zeta.md".into()));
    assert!(
        has_toast(cx, &fx.ws, ToastKind::Info, "Undo: Deleted 1 item"),
        "{:?}",
        toasts(cx, &fx.ws)
    );

    keys(cx, &fx, "ctrl-y");
    assert!(!fx.root.join("zeta.md").exists(), "redo trashed it again");
}

/// Copy/paste is undoable (A:113, `a16e8b127`): Ctrl+Z removes what the
/// paste created and leaves the source.
#[gpui_kit::test]
fn undo_removes_what_a_paste_created(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    click(cx, &fx, &fx.root.join("notes.txt"));
    keys(cx, &fx, "ctrl-c");
    click(cx, &fx, &fx.root.join("alpha"));
    keys(cx, &fx, "enter");
    keys(cx, &fx, "ctrl-v");
    assert!(fx.root.join("alpha/notes.txt").is_file());
    keys(cx, &fx, "ctrl-z");
    assert!(
        !fx.root.join("alpha/notes.txt").exists(),
        "the copy is gone"
    );
    assert!(fx.root.join("notes.txt").is_file(), "the source stays");
    assert!(names(cx, &fx).is_empty(), "the pane shows the copy gone");
}

/// `af008e067`: Undo refreshes every pane showing a changed folder, not
/// only the one that asked (no watcher event arrives in this test).
#[gpui_kit::test]
fn undo_refreshes_every_pane_showing_the_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-d");
    let panes = fx
        .ws
        .read_with(cx, |ws, _| ws.workspace().active_tab().panes().to_vec());
    assert_eq!(panes.len(), 2);
    // Type-ahead selects in the focused pane (both list the same rows).
    keys(cx, &fx, "n");
    keys(cx, &fx, "f2");
    type_text(cx, &fx, "renamed");
    press(cx, &fx, "enter");
    assert!(fx.root.join("renamed.txt").is_file());
    keys(cx, &fx, "ctrl-z");
    for id in panes {
        let listed: Vec<String> = fx.ws.read_with(cx, |ws, cx| {
            let st = &ws.pane(id).unwrap().read(cx).state;
            (0..st.len())
                .map(|i| explorer_gpui::domain::paths::basename(&st.path_at(i)).to_string())
                .collect()
        });
        assert!(
            listed.contains(&"notes.txt".into()) && !listed.contains(&"renamed.txt".into()),
            "pane {id:?} lists {listed:?}"
        );
    }
}

/// History is per window: another window's Ctrl+Z does not undo this
/// window's rename (the app's per-renderer clients).
#[gpui_kit::test]
fn each_window_undoes_only_its_own_operations(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    rename(cx, &fx, &fx.root.join("notes.txt"), "renamed");
    let (other, other_ws) = open_workspace(cx, s(&fx.root));
    common::settle(cx, other, 3);
    cx.simulate_keystrokes(other, "ctrl-z");
    common::settle(cx, other, 3);
    assert!(
        fx.root.join("renamed.txt").is_file(),
        "the other window had nothing to undo"
    );
    assert!(
        has_toast(cx, &other_ws, ToastKind::Error, "Nothing to undo"),
        "{:?}",
        toasts(cx, &other_ws)
    );
    keys(cx, &fx, "ctrl-z");
    assert!(fx.root.join("notes.txt").is_file());
}

/// A new operation after an Undo discards the Redo branch.
#[gpui_kit::test]
fn a_new_operation_discards_redo(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    rename(cx, &fx, &fx.root.join("notes.txt"), "renamed");
    keys(cx, &fx, "ctrl-z");
    run(cx, &fx, CommandId::NewFolder);
    type_text(cx, &fx, "made");
    press(cx, &fx, "enter");
    assert!(fx.root.join("made").is_dir());
    keys(cx, &fx, "ctrl-y");
    assert!(
        fx.root.join("notes.txt").is_file(),
        "the rename was not redone"
    );
    assert!(
        has_toast(cx, &fx.ws, ToastKind::Error, "Nothing to redo"),
        "{:?}",
        toasts(cx, &fx.ws)
    );
}

/// Undo racing an external change (`eaf29e6e1`, L:749): something else took
/// the old name since the rename. Undo refuses with an error toast and
/// touches neither file.
#[gpui_kit::test]
fn undo_never_overwrites_what_appeared_since(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    rename(cx, &fx, &fx.root.join("notes.txt"), "renamed");
    fs::write(fx.root.join("notes.txt"), "someone else's").unwrap();
    keys(cx, &fx, "ctrl-z");
    assert_eq!(
        fs::read_to_string(fx.root.join("notes.txt")).unwrap(),
        "someone else's"
    );
    assert_eq!(
        fs::read_to_string(fx.root.join("renamed.txt")).unwrap(),
        "notes"
    );
    assert!(
        toasts(cx, &fx.ws)
            .iter()
            .any(|(k, _)| *k == ToastKind::Error),
        "the refusal is reported: {:?}",
        toasts(cx, &fx.ws)
    );
}

/// With nothing done, Ctrl+Z says so.
#[gpui_kit::test]
fn undo_with_nothing_to_undo_reports_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-z");
    assert!(
        has_toast(cx, &fx.ws, ToastKind::Error, "Nothing to undo"),
        "{:?}",
        toasts(cx, &fx.ws)
    );
    assert_eq!(
        names(cx, &fx),
        ["alpha", "beta", "a.md", "notes.txt", "zeta.md"]
    );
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

fn shown(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<gpui_kit::ElementId>) -> bool {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).is_some())
        .unwrap()
}

/// Starts a paste of notes.txt into alpha, which already holds one: the
/// session pauses on the conflict prompt, so the job keeps running.
fn paused_copy(cx: &mut TestAppContext, fx: &Fixture) {
    fs::write(fx.root.join("alpha/notes.txt"), "old").unwrap();
    click(cx, fx, &fx.root.join("notes.txt"));
    keys(cx, fx, "ctrl-c");
    click(cx, fx, &fx.root.join("alpha"));
    keys(cx, fx, "enter");
    keys(cx, fx, "ctrl-v");
    assert!(
        shown(cx, fx, "conflict-replace"),
        "the copy waits on its prompt"
    );
}

/// `jobs-panel.spec.ts`: a long copy shows in "File Operations" once it
/// outlasts the gate (never before), with its progress, and reads
/// "Complete" when it ends.
#[gpui_kit::test]
fn a_long_copy_shows_in_the_jobs_panel_and_completes(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    paused_copy(cx, &fx);
    assert!(!shown(cx, &fx, "jobs-panel"), "not before the gate");
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    settle(cx, &fx);
    let listed = texts(cx, &fx);
    assert!(listed.iter().any(|t| t == "File Operations"), "{listed:?}");
    assert!(listed.iter().any(|t| t == "Copying"), "{listed:?}");
    assert!(listed.iter().any(|t| t == "0%"), "{listed:?}");
    cx.update_window(fx.handle, |_, w, cx| w.click("conflict-replace", cx))
        .unwrap();
    settle(cx, &fx);
    assert_eq!(
        fs::read_to_string(fx.root.join("alpha/notes.txt")).unwrap(),
        "notes"
    );
    assert!(
        texts(cx, &fx).iter().any(|t| t == "Complete"),
        "{:?}",
        texts(cx, &fx)
    );
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(5));
    settle(cx, &fx);
    assert!(!shown(cx, &fx, "jobs-panel"), "a finished job leaves");
}

fn bounds_of(
    cx: &mut TestAppContext,
    fx: &Fixture,
    id: impl Into<gpui_kit::ElementId>,
) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

/// AUD-8b (`ProgressDialog.svelte:117-215`): a file operation's row leads
/// with its 24px status column, the 14px `.spinner-small` while it runs
/// and the check once it completes; its Cancel and Dismiss are 20px icon
/// buttons, not text. "Copying" then the file name, which Dismiss clears.
/// The image rows share this row (`ui::jobs_panel::row`).
#[gpui_kit::test]
fn a_file_job_row_shows_its_status_mark_and_icon_buttons(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    paused_copy(cx, &fx);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    settle(cx, &fx);
    let status = bounds_of(cx, &fx, ("job-row-mark", 0usize)).expect("status column");
    assert_eq!(status.size.width, px(24.));
    let spinner = bounds_of(cx, &fx, ("job-row-spinner", 0usize)).expect("spinner while running");
    assert_eq!(spinner.size.width, px(14.));
    assert!(status.contains(&spinner.center()), "{status:?} {spinner:?}");
    let cancel = bounds_of(cx, &fx, ("job-row-cancel", 0usize)).expect("cancel button");
    assert_eq!((cancel.size.width, cancel.size.height), (px(20.), px(20.)));
    let panel = gpui_kit::ElementId::from(gpui_kit::SharedString::from("jobs-panel"));
    let listed: Vec<String> = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| t.path().contains(&panel))
                .map(|t| t.text().to_string())
                .collect()
        })
        .unwrap();
    assert_eq!(
        listed,
        [
            "File Operations",
            "Cancel All",
            "Copying",
            "notes.txt",
            "0%"
        ]
    );
    cx.update_window(fx.handle, |_, w, cx| w.click("conflict-replace", cx))
        .unwrap();
    settle(cx, &fx);
    assert_eq!(bounds_of(cx, &fx, ("job-row-spinner", 0usize)), None);
    assert!(
        texts(cx, &fx).iter().any(|t| t == "Complete"),
        "the outcome line"
    );
    assert_eq!(bounds_of(cx, &fx, ("job-row-cancel", 0usize)), None);
    let dismiss = bounds_of(cx, &fx, ("job-row-dismiss", 0usize)).expect("dismiss button");
    assert_eq!(
        (dismiss.size.width, dismiss.size.height),
        (px(20.), px(20.))
    );
    cx.update_window(fx.handle, |_, w, cx| {
        w.click(("job-row-dismiss", 0usize), cx)
    })
    .unwrap();
    settle(cx, &fx);
    assert!(!shown(cx, &fx, "jobs-panel"), "dismissed");
}

/// PIX-2(r) (`ProgressDialog.svelte` `.dialog-header`, `.operation-item`):
/// the title and Cancel All sit in a header bar on the secondary card fill,
/// 12px above and below and 16px in, over a divider; each row is padded
/// 12px by 16px, so the panel is the WebView's height, not 24px shorter.
#[gpui_kit::test]
fn the_file_operations_panel_has_a_header_bar_and_padded_rows(cx: &mut TestAppContext) {
    use common::paint::{painted_quads, same, top_paint, Paint};
    let fx = fixture(cx);
    paused_copy(cx, &fx);
    // Past the toast of the copy, which stands over the panel.
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(10));
    settle(cx, &fx);
    let b = |cx: &mut TestAppContext, id: gpui_kit::ElementId| {
        bounds_of(cx, &fx, id.clone()).unwrap_or_else(|| panic!("{id:?} drawn"))
    };
    let panel = b(cx, "jobs-panel".into());
    let header = b(cx, "jobs-panel-header".into());
    let heading = b(cx, "jobs-panel-heading".into());
    let all = b(cx, "jobs-cancel-all".into());
    let mark = b(cx, ("job-row-mark", 0usize).into());
    let row = b(cx, ("job-row", 0usize).into());
    // Inside the panel's 1px border.
    assert_eq!(
        header.top() - panel.top(),
        px(1.),
        "{header:?} in {panel:?}"
    );
    assert_eq!(heading.left() - panel.left(), px(17.), "{heading:?}");
    assert_eq!(panel.right() - all.right(), px(17.), "{all:?}");
    assert_eq!(all.top() - header.top(), px(12.), "{all:?} in {header:?}");
    // 12px under the button, then the 1px divider.
    assert_eq!(
        header.bottom() - all.bottom(),
        px(13.),
        "{all:?} in {header:?}"
    );
    assert_eq!(mark.left() - panel.left(), px(17.), "{mark:?}");
    assert_eq!(
        mark.top() - header.bottom(),
        px(12.),
        "{mark:?} under {header:?}"
    );
    assert_eq!(
        panel.bottom() - row.bottom(),
        px(13.),
        "{row:?} in {panel:?}"
    );

    let t = cx.read(|cx| ui::theme::Tokens::get(cx).t);
    let (quads, scale) = painted_quads(cx, fx.handle);
    let paint = |x: gpui_kit::Pixels, y: gpui_kit::Pixels| match top_paint(
        &quads,
        scale,
        gpui_kit::point(f32::from(x), f32::from(y)),
    ) {
        Some(Paint::Solid(c)) => c,
        other => panic!("{other:?} at {x:?},{y:?}"),
    };
    let between = (heading.right() + all.left()) / 2.;
    let fill = paint(between, header.center().y);
    let under = paint(between, mark.top());
    assert!(
        !same(fill, under),
        "the header bar is tinted: {fill:?} over {under:?}"
    );
    assert!(
        same(
            paint(between, header.bottom() - px(0.5)),
            ui::theme::hsla(t.divider)
        ),
        "a divider closes the header"
    );
    use common::layout::{self, Axis, Rect, Role};
    let surface = cx
        .update_window(fx.handle, |_, w, _| {
            layout::collect(
                w,
                "jobs-panel",
                &["jobs-panel"],
                Rect::of(panel),
                Axis::Y,
                |id| {
                    let row = id
                        .strip_prefix("job-row-")
                        .is_some_and(|n| n.parse::<usize>().is_ok());
                    (row || id == "jobs-panel-header").then_some(Role::Item)
                },
            )
        })
        .unwrap();
    assert_eq!(surface.nodes.len(), 2, "the header and one row");
    layout::assert_clean(&surface, "File Operations panel");
}

/// PIX-2(r) (`ProgressDialog.svelte:86-95`): while a file operation runs
/// the header offers "Cancel All", which stops every running one; it goes
/// once nothing runs.
#[gpui_kit::test]
fn cancel_all_in_the_panel_header_stops_the_running_copy(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    paused_copy(cx, &fx);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    settle(cx, &fx);
    let heading = bounds_of(cx, &fx, "jobs-panel-heading").expect("heading");
    let all = bounds_of(cx, &fx, "jobs-cancel-all").expect("Cancel All while a copy runs");
    assert!(all.left() > heading.right(), "{heading:?} {all:?}");
    assert!(texts(cx, &fx).iter().any(|t| t == "Cancel All"));
    cx.update_window(fx.handle, |_, w, cx| w.click("jobs-cancel-all", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(!shown(cx, &fx, "jobs-panel"), "the cancelled job left");
    assert!(!shown(cx, &fx, "conflict-replace"), "its prompt closed");
    assert_eq!(
        fs::read_to_string(fx.root.join("alpha/notes.txt")).unwrap(),
        "old"
    );
}

/// Fails `n` compress jobs, the last named `last`; returns their ids.
fn failed_jobs(cx: &mut TestAppContext, fx: &Fixture, n: usize, last: &str) -> Vec<u64> {
    use explorer_gpui::model::jobs::JobKind;
    let ids = (0..n)
        .map(|i| {
            let name = if i + 1 == n {
                last.to_string()
            } else {
                format!("archive-{i}.zip")
            };
            cx.update(|cx| {
                let id = ui::jobs::start(JobKind::Compress, name, None, cx);
                ui::jobs::finish(
                    id,
                    Err("No space left on device".to_string().into()),
                    false,
                    cx,
                );
                id
            })
        })
        .collect();
    settle(cx, fx);
    ids
}

/// DLG-8 (`ProgressDialog.svelte`, `operations.svelte.ts`; headless WebKit
/// at 100%, `dlgmenu-notes.md`): a failure opens the panel at once and
/// stays until cleared. With nothing running the header offers Clear and
/// the close cross: a 13px title on a 19.5px line, a 23px `.header-btn`
/// and a 22px cross, so the header is 48px. A failed row's error keeps to
/// one 16.5px line, 23.5px under the name; Clear empties the panel.
#[gpui_kit::test]
fn a_failure_stays_in_the_panel_with_the_webviews_header_and_row(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    failed_jobs(cx, &fx, 1, "big.zip");
    assert!(shown(cx, &fx, "jobs-panel"), "at once, under the gate");
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(30));
    settle(cx, &fx);
    let b = |cx: &mut TestAppContext, id: gpui_kit::ElementId| {
        bounds_of(cx, &fx, id.clone()).unwrap_or_else(|| panic!("{id:?} drawn"))
    };
    let panel = b(cx, "jobs-panel".into());
    let header = b(cx, "jobs-panel-header".into());
    let heading = b(cx, "jobs-panel-heading".into());
    let clear = b(cx, "jobs-clear".into());
    let close = b(cx, "jobs-progress-close".into());
    assert_eq!(panel.size.width, px(360.));
    assert_eq!(header.size.height, px(48.), "{header:?}");
    assert_eq!(heading.size.height, px(19.5), "13px title: {heading:?}");
    assert_eq!(clear.size.height, px(23.), "{clear:?}");
    assert_eq!((close.size.width, close.size.height), (px(22.), px(22.)));
    assert_eq!(close.left() - clear.right(), px(8.));
    assert_eq!(panel.right() - close.right(), px(17.));
    assert!(!shown(cx, &fx, "jobs-cancel-all"), "nothing runs");
    let mark = b(cx, ("job-row-mark", 0usize).into());
    let error = b(cx, ("job-row-error", 0usize).into());
    assert_eq!(error.top() - mark.top(), px(23.5), "{error:?} {mark:?}");
    assert_eq!(error.size.height, px(16.5), "one line: {error:?}");
    cx.update_window(fx.handle, |_, w, cx| w.click("jobs-clear", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(!shown(cx, &fx, "jobs-panel"), "cleared");
}

/// DLG-8: `.progress-dialog { width: min(360px, 100vw - 32px); max-height:
/// min(400px, 100vh - 32px) }`, `.operations-list { max-height: 340px;
/// overflow-y: auto }`: many jobs scroll inside the list with the thin
/// scrollbar, whose 8px gutter narrows the rows, and a narrow window
/// narrows the panel.
#[gpui_kit::test]
fn the_panel_list_scrolls_past_340px_and_narrows_with_the_window(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    failed_jobs(cx, &fx, 8, "last.zip");
    let list = bounds_of(cx, &fx, "jobs-panel-list").expect("list");
    assert_eq!(list.size.height, px(340.), "{list:?}");
    assert!(shown(cx, &fx, "jobs-panel-vbar"));
    let strip = cx
        .update_window(fx.handle, |_, w, _| {
            w.within("jobs-panel-vbar")
                .try_find("scrollbar-strip")
                .map(|e| e.bounds())
        })
        .unwrap()
        .expect("the bar's strip shows");
    let row = bounds_of(cx, &fx, ("job-row", 0usize)).expect("row");
    assert_eq!(strip.right(), list.right(), "{strip:?} {list:?}");
    assert_eq!(
        row.right(),
        strip.left() - px(16.),
        "the row's 16px padding ends at the bar's gutter: {row:?} {strip:?}"
    );
    let panel = bounds_of(cx, &fx, "jobs-panel").expect("panel");
    assert_eq!(panel.size.height, px(48. + 340. + 2.), "{panel:?}");
    gpui_kit::VisualTestContext::from_window(fx.handle, cx)
        .simulate_resize(size(px(300.), px(300.)));
    settle(cx, &fx);
    let panel = bounds_of(cx, &fx, "jobs-panel").expect("panel");
    assert_eq!(panel.size.width, px(268.), "{panel:?}");
    assert_eq!(panel.size.height, px(268.), "{panel:?}");
}

/// `jobs-panel.spec.ts`: Cancel stops a running copy before it lands; the
/// job leaves without "Complete", and nothing was replaced.
#[gpui_kit::test]
fn cancelling_a_job_stops_the_copy(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    paused_copy(cx, &fx);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    settle(cx, &fx);
    assert!(shown(cx, &fx, ("job-row-cancel", 0usize)));
    cx.update_window(fx.handle, |_, w, cx| {
        w.click(("job-row-cancel", 0usize), cx)
    })
    .unwrap();
    settle(cx, &fx);
    assert!(!shown(cx, &fx, "jobs-panel"), "the cancelled job left");
    assert!(!texts(cx, &fx).iter().any(|t| t == "Complete"));
    assert!(!shown(cx, &fx, "conflict-replace"), "its prompt closed");
    assert_eq!(
        fs::read_to_string(fx.root.join("alpha/notes.txt")).unwrap(),
        "old"
    );
}

/// Native `file-recovery.spec.ts` ("conflict Cancel leaves the copied
/// prefix undoable and never starts the suffix"): a three-item paste whose
/// second item conflicts is cancelled at the prompt; the first copy stays,
/// the third never starts, and one Undo removes the copied prefix.
#[gpui_kit::test]
fn cancelling_at_a_conflict_keeps_the_prefix_undoable(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    fs::write(alpha.join("notes.txt"), "old").unwrap();
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let sources = vec![
        fx.root.join("a.md"),
        fx.root.join("notes.txt"),
        fx.root.join("zeta.md"),
    ];
    let dest = alpha.clone();
    cx.update_window(fx.handle, |_, w, cx| {
        pane.update(cx, |p, cx| {
            p.transfer(
                sources,
                dest,
                explorer_gpui::model::mutations::TransferMode::Copy,
                w,
                cx,
            )
        })
    })
    .unwrap();
    settle(cx, &fx);
    assert!(shown(cx, &fx, "conflict-cancel"));
    cx.update_window(fx.handle, |_, w, cx| w.click("conflict-cancel", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(alpha.join("a.md").is_file(), "the prefix was copied");
    assert_eq!(fs::read_to_string(alpha.join("notes.txt")).unwrap(), "old");
    assert!(!alpha.join("zeta.md").exists(), "the suffix never started");
    keys(cx, &fx, "ctrl-z");
    assert!(
        !alpha.join("a.md").exists(),
        "undo removed the copied prefix"
    );
    assert!(fx.root.join("a.md").is_file(), "the source stays");
    assert_eq!(fs::read_to_string(alpha.join("notes.txt")).unwrap(), "old");
}

/// `cross-device-move-history.spec.ts`: a move to another filesystem
/// (`/dev/shm` when it is one) is undone through history: the file is back
/// with its bytes and gone from the other volume.
#[gpui_kit::test]
fn a_move_across_filesystems_is_undone(cx: &mut TestAppContext) {
    use std::os::unix::fs::MetadataExt as _;
    let fx = fixture(cx);
    let Ok(other) = tempfile::tempdir_in("/dev/shm") else {
        eprintln!("skipped: no /dev/shm");
        return;
    };
    let other_root = explorer_gpui::domain::wire::canonicalize(other.path()).unwrap();
    if fs::metadata(&other_root).unwrap().dev() == fs::metadata(&fx.root).unwrap().dev() {
        eprintln!("skipped: /dev/shm is on the same filesystem");
        return;
    }
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let source = fx.root.join("notes.txt");
    let dest = other_root.clone();
    cx.update_window(fx.handle, |_, w, cx| {
        pane.update(cx, |p, cx| {
            p.transfer(
                vec![source.clone()],
                dest,
                explorer_gpui::model::mutations::TransferMode::Move,
                w,
                cx,
            )
        })
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(
        fs::read_to_string(other_root.join("notes.txt")).unwrap(),
        "notes"
    );
    assert!(!source.exists(), "moved off this volume");
    keys(cx, &fx, "ctrl-z");
    assert_eq!(
        fs::read_to_string(&source).unwrap(),
        "notes",
        "undo moved it back"
    );
    assert!(!other_root.join("notes.txt").exists());
}

/// `LN:cross-device-move-history`: the directory case. A folder tree moved
/// to another filesystem is undone: every nested file is back with its
/// bytes and nothing is left on the other volume.
#[gpui_kit::test]
fn a_folder_moved_across_filesystems_is_undone(cx: &mut TestAppContext) {
    use std::os::unix::fs::MetadataExt as _;
    let fx = fixture(cx);
    let Ok(other) = tempfile::tempdir_in("/dev/shm") else {
        eprintln!("skipped: no /dev/shm");
        return;
    };
    let other_root = explorer_gpui::domain::wire::canonicalize(other.path()).unwrap();
    if fs::metadata(&other_root).unwrap().dev() == fs::metadata(&fx.root).unwrap().dev() {
        eprintln!("skipped: /dev/shm is on the same filesystem");
        return;
    }
    let source = fx.root.join("alpha");
    fs::create_dir(source.join("deep")).unwrap();
    fs::write(source.join("one.txt"), "one").unwrap();
    fs::write(source.join("deep/two.txt"), "two").unwrap();
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let dest = other_root.clone();
    cx.update_window(fx.handle, |_, w, cx| {
        pane.update(cx, |p, cx| {
            p.transfer(
                vec![source.clone()],
                dest,
                explorer_gpui::model::mutations::TransferMode::Move,
                w,
                cx,
            )
        })
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(
        fs::read_to_string(other_root.join("alpha/deep/two.txt")).unwrap(),
        "two"
    );
    assert!(!source.exists(), "moved off this volume");
    keys(cx, &fx, "ctrl-z");
    assert_eq!(fs::read_to_string(source.join("one.txt")).unwrap(), "one");
    assert_eq!(
        fs::read_to_string(source.join("deep/two.txt")).unwrap(),
        "two",
        "the nested file came back too"
    );
    assert!(
        !other_root.join("alpha").exists(),
        "nothing is left on the other volume"
    );
}

/// Work outlives the window that started it (native
/// `file-history-lifetime.spec.ts`): a transfer paused on its prompt when
/// its window closes still settles, another window showing the folder
/// re-reads it, and its job leaves every jobs panel.
#[gpui_kit::test]
fn closing_the_window_mid_transfer_still_refreshes_and_ends_the_job(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    fs::write(alpha.join("notes.txt"), "old").unwrap();
    let (other, other_ws) = open_workspace(cx, s(&alpha));
    common::settle(cx, other, 3);
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let sources = vec![
        fx.root.join("a.md"),
        fx.root.join("notes.txt"),
        fx.root.join("zeta.md"),
    ];
    let dest = alpha.clone();
    cx.update_window(fx.handle, |_, w, cx| {
        pane.update(cx, |p, cx| {
            p.transfer(
                sources,
                dest,
                explorer_gpui::model::mutations::TransferMode::Copy,
                w,
                cx,
            )
        })
    })
    .unwrap();
    settle(cx, &fx);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, _| w.remove_window())
        .unwrap();
    common::settle(cx, other, 3);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(10));
    common::settle(cx, other, 3);
    assert!(alpha.join("a.md").exists(), "the prefix landed");
    assert!(
        names_in(cx, &other_ws).contains(&"a.md".to_string()),
        "the other window re-read the folder: {:?}",
        names_in(cx, &other_ws)
    );
    let panel = cx
        .update_window(other, |_, w, _| w.try_find("jobs-panel").is_some())
        .unwrap();
    assert!(!panel, "the job left the panel");
}

/// A delete whose window closes at once still refreshes other windows.
#[gpui_kit::test]
fn closing_the_window_right_after_a_delete_still_refreshes(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let (other, other_ws) = open_workspace(cx, s(&fx.root));
    common::settle(cx, other, 3);
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let target = s(&fx.root.join("notes.txt"));
    cx.update_window(fx.handle, |_, w, cx| {
        pane.update(cx, |p, cx| p.delete(vec![(target, false)], false, w, cx));
        w.remove_window();
    })
    .unwrap();
    common::settle(cx, other, 3);
    assert!(!fx.root.join("notes.txt").exists());
    assert!(
        !names_in(cx, &other_ws).contains(&"notes.txt".to_string()),
        "{:?}",
        names_in(cx, &other_ws)
    );
}

/// `file-history-lifetime.spec.ts` ("settles an accepted Undo after its
/// window closes"): Undo is admitted when it is invoked, not when its work
/// first runs, so a window that closes in the same turn, before the work is
/// ever polled and while its history is retired, still undoes the rename,
/// and the other window lists the original name again.
#[gpui_kit::test]
fn an_undo_invoked_as_its_window_closes_is_still_carried_out(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    rename(cx, &fx, &fx.root.join("notes.txt"), "renamed");
    assert!(fx.root.join("renamed.txt").is_file());
    let (other, other_ws) = open_workspace(cx, s(&fx.root));
    common::settle(cx, other, 3);
    assert!(names_in(cx, &other_ws).contains(&"renamed.txt".to_string()));

    cx.update_window(fx.handle, |_, w, cx| {
        explorer_gpui::ui::mutations::run_history(
            explorer_gpui::model::mutations::Direction::Undo,
            w,
            cx,
        );
        w.remove_window();
    })
    .unwrap();
    common::settle(cx, other, 3);
    assert!(cx.update(|cx| ui::workspace_of(fx.handle, cx)).is_none());

    assert!(fx.root.join("notes.txt").is_file(), "the undo ran");
    assert!(!fx.root.join("renamed.txt").exists());
    let listed = names_in(cx, &other_ws);
    assert!(
        listed.contains(&"notes.txt".to_string()) && !listed.contains(&"renamed.txt".to_string()),
        "{listed:?}"
    );
}

/// Undo refused while a transfer waits on its conflict prompt (from the
/// palette's handler, as a key would be swallowed by the modal prompt)
/// still says why, though the prompt has focus.
#[gpui_kit::test]
fn a_refused_undo_reports_even_while_a_prompt_has_focus(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    rename(cx, &fx, &fx.root.join("zeta.md"), "omega");
    paused_copy(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| {
        explorer_gpui::ui::mutations::run_history(
            explorer_gpui::model::mutations::Direction::Undo,
            w,
            cx,
        )
    })
    .unwrap();
    settle(cx, &fx);
    assert!(fx.root.join("omega.md").is_file(), "nothing was undone");
    assert!(
        has_toast(
            cx,
            &fx.ws,
            ToastKind::Error,
            "File operations are still in progress"
        ),
        "{:?}",
        toasts(cx, &fx.ws)
    );
}

/// A forward effect reserves its history slot when it is asked for (so a
/// window closing right after asking cannot cancel it), and a future
/// dropped before it runs releases that slot instead of stranding it.
#[test]
fn a_forward_effect_reserves_when_asked_and_a_dropped_one_releases_its_slot() {
    let state = explorer_gpui::ui::app_state::AppState::new(None);
    let m = state.mutations.clone();
    m.register(7);
    let asked = m.delete(7, vec!["/nonexistent-batch-h/x".into()], false);
    assert!(m.summary(7).busy, "reserved at the request");
    drop(asked);
    assert!(
        !m.summary(7).busy,
        "the dropped request left no pending slot"
    );
}

/// Helper: starts a real shared transfer (as a cross-window drag does) from
/// `origin_client` into `dest_window` so both windows share the history entry.
fn shared_transfer(
    cx: &mut TestAppContext,
    dest_handle: AnyWindowHandle,
    dest_ws: &Entity<WorkspaceView>,
    sources: Vec<PathBuf>,
    dest: PathBuf,
    mode: explorer_gpui::model::mutations::TransferMode,
    origin_client: u64,
) {
    let pane = dest_ws.read_with(cx, |ws, _| ws.active_pane());
    cx.update_window(dest_handle, |_, w, cx| {
        let task = explorer_gpui::ui::mutations::run_transfer(
            pane.downgrade(),
            sources,
            mode,
            dest,
            Some(origin_client),
            w,
            cx,
        );
        task.detach();
    })
    .unwrap();
    common::settle(cx, dest_handle, 3);
}

fn wait_admitted(
    cx: &mut TestAppContext,
    rx: &mut futures::channel::oneshot::Receiver<u64>,
) -> u64 {
    for _ in 0..400 {
        cx.run_until_parked();
        if let Ok(Some(id)) = rx.try_recv() {
            return id;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("held inverse was never admitted");
}

/// `file-history-lifetime.spec.ts` ("admits a shared inverse once and
/// synchronizes both participants"): a shared cross-window move entry is
/// visible in both windows; while one window's Undo is admitted, both windows
/// observe `busy == true`, a duplicate Undo from the peer is rejected without
/// touching disk, settling publishes the identical Redo ID to both windows,
/// and Redo from the peer synchronizes back to the first window.
#[gpui_kit::test]
fn shared_history_admits_undo_once_and_syncs_redo_across_windows(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    let source = fx.root.join("notes.txt");
    let moved = alpha.join("notes.txt");
    let (child, child_ws) = open_workspace(cx, s(&alpha));
    common::settle(cx, child, 3);

    let main_id = fx.ws.read_with(cx, |ws, _| ws.client_id());
    let child_id = child_ws.read_with(cx, |ws, _| ws.client_id());
    shared_transfer(
        cx,
        child,
        &child_ws,
        vec![source.clone()],
        alpha.clone(),
        explorer_gpui::model::mutations::TransferMode::Move,
        main_id,
    );
    assert!(moved.is_file() && !source.exists());

    let mutations = cx.update(|cx| AppState::get(cx).mutations.clone());
    let main_sum = mutations.summary(main_id);
    let child_sum = mutations.summary(child_id);
    assert!(main_sum.undo_id.is_some());
    assert_eq!(
        main_sum.undo_id, child_sum.undo_id,
        "shared entry visible in both windows"
    );
    let entry_id = main_sum.undo_id.unwrap();

    // Hold main's Undo right after admission and before disk execution.
    let (mut admitted_rx, release_tx) = mutations.hold_next_inverse();
    cx.simulate_keystrokes(fx.handle, "ctrl-z");
    assert_eq!(wait_admitted(cx, &mut admitted_rx), entry_id);
    assert!(mutations.summary(main_id).busy);
    assert!(
        mutations.summary(child_id).busy,
        "peer observes busy state while shared undo is in flight"
    );
    assert!(moved.is_file() && !source.exists(), "still held on disk");

    // Duplicate Undo from peer while busy is refused and does not touch disk.
    cx.simulate_keystrokes(child, "ctrl-z");
    cx.run_until_parked();
    assert!(
        toasts(cx, &child_ws)
            .iter()
            .any(|(k, _)| *k == ToastKind::Error),
        "peer duplicate undo rejected with error toast: {:?}",
        toasts(cx, &child_ws)
    );
    assert!(moved.is_file() && !source.exists());

    // Release gate -> Undo settles on disk and syncs identical redo_id to both.
    let _ = release_tx.send(());
    common::settle(cx, fx.handle, 3);
    common::settle(cx, child, 3);
    assert!(source.is_file() && !moved.exists());
    let main_after = mutations.summary(main_id);
    let child_after = mutations.summary(child_id);
    assert!(!main_after.busy && main_after.undo_id.is_none());
    assert!(!child_after.busy && child_after.undo_id.is_none());
    assert!(main_after.redo_id.is_some());
    assert_eq!(
        main_after.redo_id, child_after.redo_id,
        "identical redo ID synced to both windows"
    );

    // Peer triggers Redo -> disk re-applies move and main observes undo_id again.
    cx.simulate_keystrokes(child, "ctrl-y");
    common::settle(cx, child, 3);
    common::settle(cx, fx.handle, 3);
    assert!(moved.is_file() && !source.exists());
    let main_redone = mutations.summary(main_id);
    let child_redone = mutations.summary(child_id);
    assert!(main_redone.undo_id.is_some() && main_redone.redo_id.is_none());
    assert_eq!(main_redone.undo_id, child_redone.undo_id);
}

/// `file-history-lifetime.spec.ts` ("settles accepted shared work after the
/// invoking child is destroyed"): closing the child window while its admitted
/// shared Undo is in flight still settles on disk, publishes Redo to the
/// surviving main window, and lets main Redo and see the updated listing.
#[gpui_kit::test]
fn shared_undo_settles_after_invoking_child_window_closes(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    let source = fx.root.join("notes.txt");
    let moved = alpha.join("notes.txt");
    let (child, child_ws) = open_workspace(cx, s(&alpha));
    common::settle(cx, child, 3);

    let main_id = fx.ws.read_with(cx, |ws, _| ws.client_id());
    let child_id = child_ws.read_with(cx, |ws, _| ws.client_id());
    shared_transfer(
        cx,
        child,
        &child_ws,
        vec![source.clone()],
        alpha.clone(),
        explorer_gpui::model::mutations::TransferMode::Move,
        main_id,
    );
    let mutations = cx.update(|cx| AppState::get(cx).mutations.clone());
    let entry_id = mutations.summary(child_id).undo_id.unwrap();

    // Child invokes Undo -> admitted -> main rejects duplicate -> child closes -> release.
    let (mut admitted_rx, release_tx) = mutations.hold_next_inverse();
    cx.simulate_keystrokes(child, "ctrl-z");
    assert_eq!(wait_admitted(cx, &mut admitted_rx), entry_id);
    assert!(mutations.summary(main_id).busy);
    cx.simulate_keystrokes(fx.handle, "ctrl-z");
    cx.run_until_parked();
    assert!(toasts(cx, &fx.ws)
        .iter()
        .any(|(k, _)| *k == ToastKind::Error));

    cx.update_window(child, |_, w, _| w.remove_window())
        .unwrap();
    drop(child_ws);
    cx.run_until_parked();
    assert!(cx.update(|cx| ui::workspace_of(child, cx)).is_none());

    let _ = release_tx.send(());
    common::settle(cx, fx.handle, 3);
    assert!(source.is_file() && !moved.exists(), "undo settled on disk");
    let after = mutations.summary(main_id);
    assert!(!after.busy && after.undo_id.is_none() && after.redo_id.is_some());
    assert!(names(cx, &fx).contains(&"notes.txt".to_string()));

    // Main can Redo the settled shared entry and its listing updates.
    keys(cx, &fx, "ctrl-y");
    assert!(moved.is_file() && !source.exists());
    assert!(!names(cx, &fx).contains(&"notes.txt".to_string()));
}

/// `file-history-lifetime.spec.ts` ("retains exact copy Undo after child
/// destruction and cycles Redo through real trash"): a shared copy Undo
/// admitted by a child that closes mid-flight still trashes the copy, and the
/// surviving window cycles Redo -> Undo -> Redo through real XDG trash with
/// exact bytes intact.
#[gpui_kit::test]
fn shared_copy_undo_survives_child_close_and_cycles_redo_through_trash(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let input = fx.root.join("copy-input");
    let output = fx.root.join("copy-output");
    fs::create_dir(&input).unwrap();
    fs::create_dir(&output).unwrap();
    let source = input.join("native-copy.txt");
    let target = output.join("native-copy.txt");
    let contents = "exact native copy payload\n";
    fs::write(&source, contents).unwrap();

    // Navigate main to copy-output and open child there too.
    let output_wire = s(&output);
    fx.ws
        .update(cx, |ws, cx| ws.navigate_active(&output_wire, cx));
    settle(cx, &fx);
    let (child, child_ws) = open_workspace(cx, output_wire.clone());
    common::settle(cx, child, 3);

    let main_id = fx.ws.read_with(cx, |ws, _| ws.client_id());
    shared_transfer(
        cx,
        child,
        &child_ws,
        vec![source.clone()],
        output.clone(),
        explorer_gpui::model::mutations::TransferMode::Copy,
        main_id,
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), contents);

    let mutations = cx.update(|cx| AppState::get(cx).mutations.clone());
    let (mut admitted_rx, release_tx) = mutations.hold_next_inverse();
    cx.simulate_keystrokes(child, "ctrl-z");
    let _ = wait_admitted(cx, &mut admitted_rx);
    assert_eq!(fs::read_to_string(&target).unwrap(), contents);

    cx.update_window(child, |_, w, _| w.remove_window())
        .unwrap();
    drop(child_ws);
    cx.run_until_parked();

    let _ = release_tx.send(());
    common::settle(cx, fx.handle, 3);
    assert!(!target.exists(), "copy undone to real trash");
    assert_eq!(fs::read_to_string(&source).unwrap(), contents);
    assert!(!names(cx, &fx).contains(&"native-copy.txt".to_string()));

    // Cycle Redo -> Undo -> Redo through real trash.
    for cycle in 0..2 {
        keys(cx, &fx, "ctrl-y");
        assert_eq!(fs::read_to_string(&target).unwrap(), contents);
        assert!(names(cx, &fx).contains(&"native-copy.txt".to_string()));
        let s = mutations.summary(main_id);
        assert!(!s.busy && s.undo_id.is_some() && s.redo_id.is_none());
        if cycle == 0 {
            keys(cx, &fx, "ctrl-z");
            assert!(!target.exists(), "repeated copy undo trashed again");
            let s = mutations.summary(main_id);
            assert!(!s.busy && s.redo_id.is_some() && s.undo_id.is_none());
        }
    }
}

/// LB:keyboard (`keyboard.spec.ts` "Ctrl+Z undoes last operation", run in
/// every view): Ctrl+Z from the focused list undoes through the shared
/// file history in Details, List and Tiles.
#[gpui_kit::test]
fn ctrl_z_undoes_in_every_view(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for (view, stem) in [
        (CommandId::ViewDetails, "in-details"),
        (CommandId::ViewList, "in-list"),
        (CommandId::ViewTiles, "in-tiles"),
    ] {
        run(cx, &fx, view);
        rename(cx, &fx, &fx.root.join("notes.txt"), stem);
        let renamed = fx.root.join(format!("{stem}.txt"));
        assert!(renamed.is_file(), "{view:?}");
        click(cx, &fx, &renamed);
        keys(cx, &fx, "ctrl-z");
        assert!(
            fx.root.join("notes.txt").is_file(),
            "{view:?}: undone on disk"
        );
        assert!(
            names(cx, &fx).contains(&"notes.txt".to_string()),
            "{view:?}: and in the listing"
        );
    }
}

/// AUD-7 (`ProgressDialog.svelte:287`, `slideUp`): the panel rises 20px
/// into place over 200 ms as it appears.
#[gpui_kit::test]
fn the_jobs_panel_rises_into_place(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| cx.set_reduce_motion(false));
    paused_copy(cx, &fx);
    // The panel first draws on the jobs ticker's beat past the gate (every
    // 250 ms); a longer step would run its animation on with the clock.
    for _ in 0..60 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(50));
        if bounds_of(cx, &fx, "jobs-panel").is_some() {
            break;
        }
    }
    let at = |cx: &mut TestAppContext, ms: u64| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
            .unwrap();
        bounds_of(cx, &fx, "jobs-panel")
            .expect("the panel")
            .bottom()
    };
    let first = at(cx, 0);
    let mid = at(cx, 50);
    let rest = at(cx, 200);
    assert_eq!(first - rest, px(20.), "it starts 20px low");
    assert!(mid < first && mid > rest, "{first:?} {mid:?} {rest:?}");
    assert_eq!(at(cx, 100), rest);
    cx.update_window(fx.handle, |_, w, cx| w.click("conflict-replace", cx))
        .unwrap();
    settle(cx, &fx);
}

/// `LN:file-forward-history`: committing a rename to the exact same name is
/// no operation, so it leaves an existing Redo stack alone (a real new
/// operation discards it: `a_new_operation_discards_redo`).
#[gpui_kit::test]
fn an_exact_same_name_rename_preserves_the_redo_stack(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    rename(cx, &fx, &fx.root.join("notes.txt"), "renamed");
    keys(cx, &fx, "ctrl-z");
    assert!(fx.root.join("notes.txt").is_file());

    // F2 on another file, retype its own stem, Enter: the same name.
    rename(cx, &fx, &fx.root.join("zeta.md"), "zeta");
    assert!(fx.root.join("zeta.md").is_file(), "nothing was renamed");

    keys(cx, &fx, "ctrl-y");
    assert!(
        fx.root.join("renamed.txt").is_file() && !fx.root.join("notes.txt").exists(),
        "the earlier rename was still there to redo"
    );
    assert!(
        !has_toast(cx, &fx.ws, ToastKind::Error, "Nothing to redo"),
        "{:?}",
        toasts(cx, &fx.ws)
    );
}

/// `LN:file-batch-outcome`: one item of a moved batch cannot be put back
/// (its old name is taken again). Undo stops there, keeps what it already
/// put back, leaves the blocker and the blocked item as they are and reports
/// the error; once the blocker is gone, the next Undo finishes the batch.
#[gpui_kit::test]
fn an_undo_blocked_on_one_item_reports_and_finishes_on_retry(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    click(cx, &fx, &fx.root.join("a.md"));
    keys(cx, &fx, "ctrl-a");
    let (from, to) = (
        entry_id(&fx.root.join("notes.txt")),
        entry_id(&fx.root.join("alpha")),
    );
    cx.update_window(fx.handle, |_, w, cx| w.drag_to(from, to, cx))
        .unwrap();
    settle(cx, &fx);
    for moved in ["beta", "a.md", "notes.txt", "zeta.md"] {
        assert!(fx.root.join("alpha").join(moved).exists(), "{moved} moved");
    }
    // Someone else takes one old name.
    fs::write(fx.root.join("notes.txt"), "someone else's").unwrap();

    keys(cx, &fx, "ctrl-z");
    assert!(
        toasts(cx, &fx.ws)
            .iter()
            .any(|(k, _)| *k == ToastKind::Error),
        "the partial failure is reported: {:?}",
        toasts(cx, &fx.ws)
    );
    assert_eq!(
        fs::read_to_string(fx.root.join("notes.txt")).unwrap(),
        "someone else's",
        "the blocker is untouched"
    );
    assert_eq!(
        fs::read_to_string(fx.root.join("alpha/notes.txt")).unwrap(),
        "notes",
        "the blocked item stays where it is"
    );
    assert!(
        fx.root.join("zeta.md").is_file(),
        "what was undone before the failure stays undone"
    );

    // The blocker goes away: the next Undo finishes the same batch.
    fs::remove_file(fx.root.join("notes.txt")).unwrap();
    keys(cx, &fx, "ctrl-z");
    for back in ["a.md", "notes.txt", "zeta.md"] {
        assert!(fx.root.join(back).is_file(), "{back} is back");
    }
    assert!(fx.root.join("beta").is_dir(), "beta is back");
    assert_eq!(
        fs::read_to_string(fx.root.join("notes.txt")).unwrap(),
        "notes"
    );
    assert!(
        fs::read_dir(fx.root.join("alpha"))
            .unwrap()
            .next()
            .is_none(),
        "nothing of the batch is left in alpha"
    );
}

/// `LN:file-batch-outcome`: undoing a delete whose original folder was
/// removed since recreates the missing parents and restores the file.
#[gpui_kit::test]
fn undoing_a_delete_recreates_the_missing_parent_folders(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let deep = fx.root.join("alpha/one/two");
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("f.txt"), "payload").unwrap();
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&s(&deep), cx));
    settle(cx, &fx);
    click(cx, &fx, &deep.join("f.txt"));
    keys(cx, &fx, "delete");
    if cx
        .update_window(fx.handle, |_, w, cx| {
            explorer_gpui::ui::modal::is_open(w, cx)
        })
        .unwrap()
    {
        press(cx, &fx, "enter");
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        settle(cx, &fx);
    }
    assert!(!deep.join("f.txt").exists(), "trashed");
    fx.ws
        .update(cx, |ws, cx| ws.navigate_active(&s(&fx.root), cx));
    settle(cx, &fx);
    fs::remove_dir_all(fx.root.join("alpha/one")).unwrap();

    keys(cx, &fx, "ctrl-z");
    assert_eq!(
        fs::read_to_string(deep.join("f.txt")).unwrap(),
        "payload",
        "restored through the recreated folders"
    );
}

/// Another managed operation's read claim on `root`'s whole subtree, held
/// until the returned admission is finished: what a running copy out of the
/// folder holds (#740, #749).
fn hold_claim_on(
    cx: &mut TestAppContext,
    root: &Path,
) -> explorer_platform::files::recovery::context::MutationAdmission {
    use explorer_platform::files::recovery::resources::{Access, Request, Scope};
    let mutations = cx.update(|cx| AppState::get(cx).mutations.clone());
    futures::executor::block_on(mutations.runtime().admit(vec![Request {
        path: root.to_path_buf(),
        access: Access::Read,
        scope: Scope::Subtree,
    }]))
    .expect("the claim is free")
}

fn delete_selected(cx: &mut TestAppContext, fx: &Fixture) {
    keys(cx, fx, "delete");
    press(cx, fx, "enter");
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    settle(cx, fx);
}

fn error_toasts(cx: &mut TestAppContext, fx: &Fixture) -> usize {
    toasts(cx, &fx.ws)
        .iter()
        .filter(|(k, _)| *k == ToastKind::Error)
        .count()
}

/// #749 (`6f8b86fde`, `L:749-inverse-rename-admission`): Undo and Redo of a
/// rename go through the same filesystem admission as the rename itself, so
/// while another managed operation holds the folder neither renames
/// anything. Once the claim is released the same Undo, still in history,
/// goes through.
#[gpui_kit::test]
fn a_rename_undo_and_redo_wait_for_a_claim_another_operation_holds(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    rename(cx, &fx, &fx.root.join("notes.txt"), "renamed");
    assert!(fx.root.join("renamed.txt").is_file());

    let claim = hold_claim_on(cx, &fx.root);
    keys(cx, &fx, "ctrl-z");
    assert!(
        fx.root.join("renamed.txt").is_file() && !fx.root.join("notes.txt").exists(),
        "Undo renamed under another operation's claim"
    );
    assert_eq!(error_toasts(cx, &fx), 1, "{:?}", toasts(cx, &fx.ws));
    claim.finish().unwrap();

    keys(cx, &fx, "ctrl-z");
    assert!(fx.root.join("notes.txt").is_file(), "Undo goes through");

    let claim = hold_claim_on(cx, &fx.root);
    keys(cx, &fx, "ctrl-y");
    assert!(
        fx.root.join("notes.txt").is_file() && !fx.root.join("renamed.txt").exists(),
        "Redo renamed under another operation's claim"
    );
    claim.finish().unwrap();
    keys(cx, &fx, "ctrl-y");
    assert!(fx.root.join("renamed.txt").is_file(), "Redo goes through");
}

/// #740 (`db0bf7ac5`, `L:740-inverse-trash-admission`): Undo of a delete
/// (restoring from the trash) and Redo (trashing again) are admitted like
/// the delete, so neither touches a folder another managed operation holds.
#[gpui_kit::test]
fn a_trash_undo_and_redo_wait_for_a_claim_another_operation_holds(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    click(cx, &fx, &fx.root.join("zeta.md"));
    delete_selected(cx, &fx);
    assert!(!fx.root.join("zeta.md").exists(), "trashed");

    let claim = hold_claim_on(cx, &fx.root);
    keys(cx, &fx, "ctrl-z");
    assert!(
        !fx.root.join("zeta.md").exists(),
        "Undo restored into a folder another operation holds"
    );
    assert_eq!(error_toasts(cx, &fx), 1, "{:?}", toasts(cx, &fx.ws));
    claim.finish().unwrap();

    keys(cx, &fx, "ctrl-z");
    assert_eq!(
        fs::read_to_string(fx.root.join("zeta.md")).unwrap(),
        "# zeta"
    );

    let claim = hold_claim_on(cx, &fx.root);
    keys(cx, &fx, "ctrl-y");
    assert!(
        fx.root.join("zeta.md").is_file(),
        "Redo trashed a file in a folder another operation holds"
    );
    claim.finish().unwrap();
    keys(cx, &fx, "ctrl-y");
    assert!(!fx.root.join("zeta.md").exists(), "Redo goes through");
}

/// #740: Undo of a paste (trashing the copy it made) is admitted too.
#[gpui_kit::test]
fn a_paste_undo_waits_for_a_claim_another_operation_holds(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    click(cx, &fx, &fx.root.join("notes.txt"));
    keys(cx, &fx, "ctrl-c");
    click(cx, &fx, &fx.root.join("alpha"));
    keys(cx, &fx, "enter");
    keys(cx, &fx, "ctrl-v");
    let copy = fx.root.join("alpha/notes.txt");
    assert!(copy.is_file());

    let claim = hold_claim_on(cx, &fx.root);
    keys(cx, &fx, "ctrl-z");
    assert!(copy.is_file(), "Undo trashed the copy under another claim");
    claim.finish().unwrap();
    keys(cx, &fx, "ctrl-z");
    assert!(!copy.exists(), "Undo goes through");
}

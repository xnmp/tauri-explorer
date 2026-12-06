//! Headless UI tests for the OS file clipboard: real files in temp dirs, the
//! real workspace, and the in-process clipboard (`model::clipboard::Memory`)
//! standing in for the system one, so no test touches the user's clipboard.
//! The tests act as "another program" through it and assert what the user
//! sees: files on disk, what is drawn as cut, and the toasts.
//!
//! The real platform worker is exercised against a private X server by
//! `clipboard_interop.rs`.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::domain::clipboard::CUT_ALREADY_PASTED;
use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::model::clipboard::{Memory, OsClipboard as _};
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::pane::{PaneEvent, ToastKind};
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext,
    WindowBounds, WindowOptions,
};
use tempfile::TempDir;

type Toasts = Rc<RefCell<Vec<(ToastKind, String)>>>;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    clipboard: Memory,
    toasts: Toasts,
}

fn s(p: &Path) -> String {
    explorer_gpui::domain::wire::to_wire(p)
}

/// root/{alpha/, beta/, notes.txt, zeta.md}, plus outside/photo.txt that
/// "another program" copies.
fn fixture(cx: &mut TestAppContext) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let root = base.join("root");
    fs::create_dir_all(root.join("alpha")).unwrap();
    fs::create_dir(root.join("beta")).unwrap();
    fs::create_dir(base.join("outside")).unwrap();
    fs::write(root.join("notes.txt"), "notes").unwrap();
    fs::write(root.join("zeta.md"), "# zeta").unwrap();
    fs::write(base.join("outside/photo.txt"), "photo").unwrap();
    let start = s(&root);
    let clipboard = Memory::default();
    let os = clipboard.clone();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        state.os_clipboard = Rc::new(os);
        ui::init(state, cx);
        cx.set_reduce_motion(true);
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
        clipboard,
        toasts: Rc::default(),
    };
    settle(cx, &fx);
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let sink = fx.toasts.clone();
    cx.update(|cx| {
        cx.subscribe(&pane, move |_, ev: &PaneEvent, _| {
            if let PaneEvent::Toast(kind, msg) = ev {
                sink.borrow_mut().push((*kind, msg.clone()));
            }
        })
        .detach()
    });
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
            .unwrap();
    }
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

fn select(cx: &mut TestAppContext, fx: &Fixture, prefix: &str) {
    cx.executor().advance_clock(Duration::from_secs(1));
    let strokes: Vec<String> = prefix.chars().map(String::from).collect();
    keys(cx, fx, &strokes.join(" "));
}

fn open(cx: &mut TestAppContext, fx: &Fixture, prefix: &str) {
    select(cx, fx, prefix);
    keys(cx, fx, "enter");
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run(id));
    settle(cx, fx);
}

fn is_cut(cx: &mut TestAppContext, path: &Path) -> bool {
    cx.read(|cx| AppState::get(cx).clipboard.is_cut(&s(path)))
}

fn toasts(fx: &Fixture) -> Vec<(ToastKind, String)> {
    fx.toasts.borrow().clone()
}

fn snapshot_revision(fx: &Fixture) -> u64 {
    futures::executor::block_on(fx.clipboard.snapshot())
        .unwrap()
        .revision
}

/// Copy puts the files on the OS clipboard, where another program reads
/// them; Paste copies them in.
#[gpui_kit::test]
fn copy_publishes_the_files_to_the_system_clipboard(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-c");
    assert_eq!(fx.clipboard.os_paths(), [s(&fx.root.join("notes.txt"))]);
    assert_eq!(
        toasts(&fx),
        [(ToastKind::Clipboard { cut: false }, "Copied: notes.txt".to_string())]
    );
    assert!(
        !is_cut(cx, &fx.root.join("notes.txt")),
        "a copy is not dimmed"
    );
    open(cx, &fx, "a");
    keys(cx, &fx, "ctrl-v");
    assert_eq!(
        fs::read_to_string(fx.root.join("alpha/notes.txt")).unwrap(),
        "notes"
    );
    assert!(
        fx.root.join("notes.txt").exists(),
        "a copy leaves the source"
    );
}

/// Files another program copied paste as a Copy, never a move.
#[gpui_kit::test]
fn files_another_program_copied_paste_as_a_copy(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let photo = fx.root.parent().unwrap().join("outside/photo.txt");
    fx.clipboard.replace_externally(vec![s(&photo)]);
    keys(cx, &fx, "ctrl-v");
    assert_eq!(
        fs::read_to_string(fx.root.join("photo.txt")).unwrap(),
        "photo"
    );
    assert!(photo.exists(), "the other program's file stays");
}

/// A Cut dims its items and moves them on Paste; the move consumes it.
#[gpui_kit::test]
fn a_cut_dims_its_items_and_one_paste_moves_them(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-x");
    assert!(is_cut(cx, &fx.root.join("notes.txt")));
    assert_eq!(
        toasts(&fx),
        [(ToastKind::Clipboard { cut: true }, "Cut: notes.txt".to_string())]
    );
    open(cx, &fx, "a");
    keys(cx, &fx, "ctrl-v");
    assert!(fx.root.join("alpha/notes.txt").exists());
    assert!(!fx.root.join("notes.txt").exists(), "moved");
    assert!(
        cx.read(|cx| AppState::get(cx).clipboard.content().is_none()),
        "consumed"
    );
}

/// A Cut whose lease another paste holds (another window, #871) is not
/// moved again: the user is told it was already pasted.
#[gpui_kit::test]
fn a_cut_another_paste_holds_is_not_moved_twice(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-x");
    let revision = snapshot_revision(&fx);
    assert!(futures::executor::block_on(fx.clipboard.claim_cut(revision)).unwrap());
    open(cx, &fx, "a");
    keys(cx, &fx, "ctrl-v");
    assert!(fx.root.join("notes.txt").exists(), "not moved");
    assert!(!fx.root.join("alpha/notes.txt").exists());
    assert_eq!(
        toasts(&fx).last(),
        Some(&(ToastKind::Info, CUT_ALREADY_PASTED.to_string()))
    );
}

/// A worker error while claiming the Cut is reported as the error it is,
/// not as "already pasted"; nothing moves and the Cut stays pasteable.
#[gpui_kit::test]
fn a_failed_claim_is_reported_and_the_cut_stays(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-x");
    fx.clipboard.fail_claims(Some("clipboard worker stopped"));
    open(cx, &fx, "a");
    keys(cx, &fx, "ctrl-v");
    assert!(fx.root.join("notes.txt").exists(), "not moved");
    assert_eq!(
        toasts(&fx).last(),
        Some(&(
            ToastKind::Error,
            "Paste failed: clipboard worker stopped".to_string()
        ))
    );
    fx.clipboard.fail_claims(None);
    keys(cx, &fx, "ctrl-v");
    assert!(fx.root.join("alpha/notes.txt").exists(), "pasted on retry");
    assert!(!fx.root.join("notes.txt").exists());
}

/// Another program replacing the clipboard after a Cut wins: Paste copies
/// its files, and the cut items stay put and stop showing as cut.
#[gpui_kit::test]
fn a_replaced_cut_is_never_moved(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-x");
    let zeta = fx.root.join("zeta.md");
    fx.clipboard.replace_externally(vec![s(&zeta)]);
    open(cx, &fx, "a");
    keys(cx, &fx, "ctrl-v");
    assert!(
        fx.root.join("alpha/zeta.md").exists(),
        "the new list pasted"
    );
    assert!(zeta.exists(), "as a copy");
    assert!(fx.root.join("notes.txt").exists(), "the old cut stayed");
    assert!(!fx.root.join("alpha/notes.txt").exists());
    assert!(!is_cut(cx, &fx.root.join("notes.txt")));
}

/// A backend that cannot prove it owns the clipboard refuses Cut (#835):
/// the user is told, and nothing is drawn as cut.
#[gpui_kit::test]
fn a_refused_cut_is_reported_and_nothing_is_dimmed(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fx.clipboard
        .refuse_cut(Some("Could not verify native Cut clipboard ownership"));
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-x");
    assert_eq!(
        toasts(&fx),
        [(
            ToastKind::Error,
            "Cut failed: Could not verify native Cut clipboard ownership".to_string()
        )]
    );
    assert!(!is_cut(cx, &fx.root.join("notes.txt")));
}

/// An unreadable system clipboard (no clipboard tool, no session) is
/// reported when Paste finds nothing else to paste (#401).
#[gpui_kit::test]
fn an_unreadable_clipboard_is_reported_when_nothing_pastes(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fx.clipboard.set_unreadable(true);
    keys(cx, &fx, "ctrl-v");
    assert_eq!(
        toasts(&fx).last(),
        Some(&(
            ToastKind::Error,
            "Reading the system clipboard failed: wl-paste is not installed".to_string()
        ))
    );
    assert_eq!(fs::read_dir(&fx.root).unwrap().count(), 4, "nothing pasted");
}

/// With no files on the clipboard, a copied image is saved into the folder.
#[gpui_kit::test]
fn a_copied_image_pastes_as_a_file(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-v");
    assert_eq!(
        toasts(&fx).last(),
        Some(&(ToastKind::Error, "Nothing in clipboard".to_string()))
    );
    fx.clipboard.set_image(Some(b"\x89PNG fake".to_vec()));
    run(cx, &fx, CommandId::Paste);
    assert!(fx.root.join("img-clipboard.png").is_file());
    assert_eq!(
        toasts(&fx).last(),
        Some(&(
            ToastKind::Success,
            "Clipboard image saved to root".to_string()
        ))
    );
}

/// A cut item renamed before the paste moves under its new name.
#[gpui_kit::test]
fn a_renamed_cut_item_moves_under_its_new_name(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-x");
    keys(cx, &fx, "f2");
    cx.update_window(fx.handle, |_, w, cx| w.input("renamed", cx))
        .unwrap();
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| w.press("enter", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(fx.root.join("renamed.txt").exists());
    assert!(is_cut(cx, &fx.root.join("renamed.txt")), "still cut");
    assert_eq!(fx.clipboard.os_paths(), [s(&fx.root.join("renamed.txt"))]);
    open(cx, &fx, "a");
    keys(cx, &fx, "ctrl-v");
    assert!(fx.root.join("alpha/renamed.txt").exists());
    assert!(!fx.root.join("renamed.txt").exists());
}

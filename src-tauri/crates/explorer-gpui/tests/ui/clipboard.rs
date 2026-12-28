//! Headless UI tests for the OS file clipboard: real files in temp dirs, the
//! real workspace, and the in-process clipboard (`model::clipboard::Memory`)
//! standing in for the system one, so no test touches the user's clipboard.
//! The tests act as "another program" through it and assert what the user
//! sees: files on disk, what is drawn as cut, and the toasts.
//!
//! The real platform worker is exercised against a private X server by
//! `clipboard_interop.rs`.

use crate::common;

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::domain::clipboard::{Op, CUT_ALREADY_PASTED};
use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::model::clipboard::{Memory, OsClipboard as _};
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::model::workspace::PaneId;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::pane::{PaneEvent, ToastKind};
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, ExternalPaths, FileDropEvent,
    Point, SharedString, TestAppContext, WindowBounds, WindowOptions,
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
    common::wire(p)
}

/// root/{alpha/, beta/, notes.txt, zeta.md}, plus outside/photo.txt that
/// "another program" copies.
fn fixture(cx: &mut TestAppContext) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let base = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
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
        state.settings.new_tab_home = false;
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
    common::settle(cx, fx.handle, 3);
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
    cx.dispatch_action(fx.handle, Run::keys(id));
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

/// #2144 (dev #2145): after a palette switch to List or Tiles, the list
/// still takes keys: type-ahead selects and Ctrl+C copies (the WebView's
/// focus fell to `body` once the switch unmounted the focused row).
#[gpui_kit::test]
fn the_list_takes_keys_after_a_palette_view_switch(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    use explorer_gpui::domain::navigation::ViewMode;
    select(cx, &fx, "a");
    for (view, mode, prefix, name) in [
        ("List View", ViewMode::List, "z", "zeta.md"),
        ("Tiles View", ViewMode::Tiles, "n", "notes.txt"),
    ] {
        keys(cx, &fx, "ctrl-shift-p");
        cx.simulate_input(fx.handle, view);
        keys(cx, &fx, "enter");
        let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
        assert_eq!(pane.read_with(cx, |p, _| p.state.view), mode);
        select(cx, &fx, prefix);
        keys(cx, &fx, "ctrl-c");
        assert_eq!(fx.clipboard.os_paths(), [s(&fx.root.join(name))], "{view}");
    }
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
        [(
            ToastKind::Clipboard { cut: false },
            "Copied: notes.txt".to_string()
        )]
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

/// `beeb9d157`: Copy chosen from the context menu reaches the system
/// clipboard and the menu closes; closing it never abandons the copy.
#[gpui_kit::test]
fn copy_from_the_context_menu_reaches_the_clipboard_and_closes_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let id = SharedString::from(format!("entry-{}", s(&fx.root.join("notes.txt"))));
    cx.update_window(fx.handle, |_, w, cx| w.right_click(id, cx))
        .unwrap();
    settle(cx, &fx);
    // 4×2 tile grid: Open(0), Open with(1), Cut(2), Copy(3).
    cx.update_window(fx.handle, |_, w, cx| {
        w.within("popup-menu").click(3usize, cx)
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(fx.clipboard.os_paths(), [s(&fx.root.join("notes.txt"))]);
    assert!(cx
        .update_window(fx.handle, |_, w, _| w.try_find("popup-menu").is_none())
        .unwrap());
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
        [(
            ToastKind::Clipboard { cut: true },
            "Cut: notes.txt".to_string()
        )]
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

// ── Clipboard image progress (#722, `ClipboardImageProgress`) ──────────────

/// Each image-paste progress card drawn now: its texts, its bounds and its
/// bar's bounds, in drawing order.
fn image_pastes(cx: &mut TestAppContext, fx: &Fixture) -> Vec<(Vec<String>, Bounds2, Bounds2)> {
    cx.update_window(fx.handle, |_, w, _| {
        let all = common::layout::observed(w, "toasts");
        let cards: Vec<_> = all
            .iter()
            .filter(|o| {
                o.id().starts_with("image-paste-")
                    && !o.id().starts_with("image-paste-bar-")
                    && !o.id().starts_with("image-paste-destination-")
            })
            .collect();
        cards
            .iter()
            .map(|card| {
                let id = card.id().to_string();
                let texts = gpui_kit::base::test_support::texts(w)
                    .into_iter()
                    .filter(|t| t.path().iter().any(|e| e.to_string() == id))
                    .map(|t| t.text().to_string())
                    .collect();
                let bar = all
                    .iter()
                    .find(|o| o.id().starts_with("image-paste-bar-") && o.path.contains(&id))
                    .map(|o| o.rect)
                    .expect("a progress card draws its bar");
                (texts, card.rect, bar)
            })
            .collect()
    })
    .unwrap()
}

type Bounds2 = common::layout::Rect;

/// Paste falls back to the copied image: its progress card shows before
/// the image is written, names the captured folder, keeps naming it after
/// the pane moves on, and leaves once the image is saved there.
#[gpui_kit::test]
fn a_clipboard_image_paste_shows_progress_until_it_is_saved(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fx.clipboard.set_image(Some(b"\x89PNG fake".to_vec()));
    let gate = fx.clipboard.hold_image_paste();
    keys(cx, &fx, "ctrl-v");
    let root = s(&fx.root);
    let shown = image_pastes(cx, &fx);
    assert_eq!(shown.len(), 1, "one paste in flight: {shown:?}");
    let (texts, card, bar) = &shown[0];
    assert_eq!(
        texts,
        &vec![
            "Pasting clipboard image into root\u{2026}".to_string(),
            root.clone()
        ]
    );
    assert_eq!(card.width(), 320., "min(320px, 100vw - 64px) at 1200px");
    assert_eq!(bar.height(), 5., "the 5px striped bar");
    assert!(
        bar.x0 > card.x0 && bar.x1 < card.x1,
        "the bar sits inside the card's padding"
    );
    assert!(!fx.root.join("img-clipboard.png").exists());
    // The pane navigates away; the paste still names (and writes into) root.
    open(cx, &fx, "a");
    assert_eq!(image_pastes(cx, &fx)[0].0[1], root);
    gate.send(()).unwrap();
    settle(cx, &fx);
    assert!(
        image_pastes(cx, &fx).is_empty(),
        "progress leaves when saved"
    );
    assert!(fx.root.join("img-clipboard.png").is_file());
    assert!(!fx.root.join("alpha/img-clipboard.png").exists());
    assert_eq!(
        toasts(&fx).last(),
        Some(&(
            ToastKind::Success,
            "Clipboard image saved to root".to_string()
        ))
    );
}

/// In a narrow window the card shrinks to the window less 64px.
#[gpui_kit::test]
fn the_image_paste_card_fits_a_narrow_window(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.simulate_window_resize(fx.handle, size(px(300.), px(600.)));
    settle(cx, &fx);
    fx.clipboard.set_image(Some(b"\x89PNG fake".to_vec()));
    let gate = fx.clipboard.hold_image_paste();
    keys(cx, &fx, "ctrl-shift-v");
    let shown = image_pastes(cx, &fx);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].1.width(), 236., "100vw - 64px");
    assert!(
        shown[0].1.x1 <= 300. - 16. + 0.5,
        "16px inside the right edge"
    );
    drop(gate);
    settle(cx, &fx);
    assert!(image_pastes(cx, &fx).is_empty());
}

/// Paste Image (Ctrl+Shift+V) saves the image without probing for files,
/// and its failures are reported by folder and end the progress.
#[gpui_kit::test]
fn paste_image_reports_what_went_wrong(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-v");
    assert!(image_pastes(cx, &fx).is_empty());
    assert_eq!(
        toasts(&fx).last(),
        Some(&(
            ToastKind::Error,
            "Could not paste clipboard image into root: No image data in clipboard".to_string()
        ))
    );
    fx.clipboard.set_image(Some(b"\x89PNG fake".to_vec()));
    fx.clipboard.fail_image_paste(Some("disk full"));
    run(cx, &fx, CommandId::PasteImage);
    assert_eq!(
        toasts(&fx).last(),
        Some(&(
            ToastKind::Error,
            "Could not paste clipboard image into root: disk full".to_string()
        ))
    );
    fx.clipboard.fail_image_paste(None);
    keys(cx, &fx, "ctrl-shift-v");
    assert!(fx.root.join("img-clipboard.png").is_file());
    assert!(image_pastes(cx, &fx).is_empty());
}

/// Paste's image probe failing is reported as such, not as an empty
/// clipboard, and ends the progress the probe began under.
#[gpui_kit::test]
fn a_failed_image_probe_is_reported_and_ends_the_progress(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fx.clipboard.fail_image_probe(Some("no wl-paste"));
    keys(cx, &fx, "ctrl-v");
    assert!(image_pastes(cx, &fx).is_empty());
    assert_eq!(
        toasts(&fx),
        [(
            ToastKind::Error,
            "Could not read clipboard image: no wl-paste".to_string()
        )]
    );
}

/// `LB:clipboard-paste` (`e2e/clipboard-paste.spec.ts`, #296): "Paste Clipboard
/// as Text File" (`edit.pasteAsTextFile`) creates a timestamped `pasted-*.txt`
/// containing the clipboard's plain text and no-ops when the clipboard is empty.
#[gpui_kit::test]
fn paste_clipboard_as_text_file_writes_timestamped_txt(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // Empty clipboard -> no file created.
    cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(String::new())));
    run(cx, &fx, CommandId::PasteAsTextFile);
    assert!(
        !fs::read_dir(&fx.root)
            .unwrap()
            .filter_map(Result::ok)
            .any(|e| e
                .file_name()
                .to_str()
                .is_some_and(|n| n.starts_with("pasted-"))),
        "empty clipboard must not create a file"
    );

    let payload = "hello from the clipboard 12345";
    cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(payload.into())));
    run(cx, &fx, CommandId::PasteAsTextFile);
    let created = (0..30).find_map(|_| {
        settle(cx, &fx);
        let found = fs::read_dir(&fx.root)
            .unwrap()
            .filter_map(Result::ok)
            .find(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|n| n.starts_with("pasted-") && n.ends_with(".txt"))
            });
        if found.is_none() {
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        found
    });
    let created = created.expect("pasted-*.txt created");
    assert_eq!(fs::read_to_string(created.path()).unwrap(), payload);
}

// ── The clipboard icon and its card (#2470, #2478) ─────────────────────────

fn bounds(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Option<Bounds<gpui_kit::Pixels>> {
    let id = SharedString::from(id.to_string());
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

fn active(cx: &mut TestAppContext, fx: &Fixture) -> PaneId {
    fx.ws.read_with(cx, |ws, _| ws.workspace().active_pane())
}

/// Where the active pane draws its icon or `part` of its card.
fn part(cx: &mut TestAppContext, fx: &Fixture, part: &str) -> Option<Bounds<gpui_kit::Pixels>> {
    let id = active(cx, fx);
    bounds(cx, fx, &format!("clipboard-{part}-{id}"))
}

fn icon(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    part(cx, fx, "icon").is_some()
}

fn hover(cx: &mut TestAppContext, fx: &Fixture, at: gpui_kit::Point<gpui_kit::Pixels>) {
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_mouse_move(at, None, Default::default());
    settle(cx, fx);
}

/// Puts the pointer on the icon, which opens the card.
fn open_card(cx: &mut TestAppContext, fx: &Fixture) -> Option<Bounds<gpui_kit::Pixels>> {
    let icon = part(cx, fx, "icon").expect("the icon");
    hover(cx, fx, icon.center());
    part(cx, fx, "card")
}

/// Clicks `part` of the card in the pane `id`.
fn click(cx: &mut TestAppContext, fx: &Fixture, id: PaneId, part: &str) {
    let part = SharedString::from(format!("clipboard-{part}-{id}"));
    cx.update_window(fx.handle, |_, w, cx| w.click(part, cx))
        .unwrap();
    settle(cx, fx);
}

fn go(cx: &mut TestAppContext, fx: &Fixture, dir: &Path) {
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    pane.update(cx, |p, cx| p.navigate_exact(&s(dir), cx));
    settle(cx, fx);
}

/// The icon shows away from the copied file's folder. Once the file is
/// pasted it stays away there, but not elsewhere.
#[gpui_kit::test]
fn the_icon_offers_a_copy_and_stays_away_where_it_did(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-c");
    assert!(!icon(cx, &fx), "the file is right here");
    go(cx, &fx, &fx.root.join("alpha"));
    assert!(icon(cx, &fx));
    keys(cx, &fx, "ctrl-v");
    assert!(fx.root.join("alpha/notes.txt").exists());
    assert!(!icon(cx, &fx), "pasted here already");
    go(cx, &fx, &fx.root.join("beta"));
    assert!(icon(cx, &fx));
}

/// A pasted Cut leaves nothing to offer, though the OS clipboard still
/// lists where the files were.
#[gpui_kit::test]
fn the_icon_goes_with_a_pasted_cut(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-x");
    go(cx, &fx, &fx.root.join("alpha"));
    keys(cx, &fx, "ctrl-v");
    assert!(fx.root.join("alpha/notes.txt").exists());
    assert!(!fx.root.join("notes.txt").exists());
    assert!(!fx.clipboard.os_paths().is_empty());
    for dir in ["alpha", "beta", ""] {
        go(cx, &fx, &fx.root.join(dir));
        assert!(!icon(cx, &fx), "in {dir:?}");
    }
}

/// The card's lines, inside it from top to bottom: the last says which keys
/// paste now, and goes when none do.
#[gpui_kit::test]
fn the_card_names_the_keys_that_paste(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-c");
    go(cx, &fx, &fx.root.join("alpha"));
    let hint = |cx: &mut TestAppContext, keys: Option<&str>| {
        cx.update(|cx| {
            let key = explorer_gpui::domain::commands::spec(CommandId::Paste).key;
            let own = [(key.to_string(), keys.map(String::from))].into();
            AppState::set_keybindings(cx, own)
        });
        settle(cx, &fx);
        let card = open_card(cx, &fx).unwrap();
        cx.update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| card.contains(&t.bounds().center()))
                .filter(|t| t.bounds().bottom() <= card.bottom())
                .map(|t| t.text().to_string())
                // Not the toast of the copy, which stands over the icon.
                .find(|t| t.contains("to paste") && !t.starts_with("Copied"))
        })
        .unwrap()
    };
    let shown = |keys| {
        let keys = explorer_gpui::domain::commands::shortcut_label(keys);
        Some(format!("{keys} to paste"))
    };
    assert_eq!(hint(cx, Some("Ctrl+V")), shown("ctrl-v"));
    assert_eq!(hint(cx, Some("Ctrl+Alt+V")), shown("ctrl-alt-v"));
    assert_eq!(hint(cx, None), None);
}

/// Dismiss hides the icon and leaves the clipboard alone; copying the same
/// file again brings it back.
#[gpui_kit::test]
fn a_dismissed_card_returns_with_the_next_copy(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-c");
    go(cx, &fx, &fx.root.join("alpha"));
    let id = active(cx, &fx);
    open_card(cx, &fx).unwrap();
    click(cx, &fx, id, "dismiss");
    assert!(!icon(cx, &fx));
    go(cx, &fx, &fx.root.join("beta"));
    assert!(!icon(cx, &fx));
    keys(cx, &fx, "ctrl-v");
    assert!(fx.root.join("beta/notes.txt").exists(), "Paste still works");
    go(cx, &fx, &fx.root);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-c");
    go(cx, &fx, &fx.root.join("alpha"));
    assert!(icon(cx, &fx));
}

/// The source folder's name goes there and selects the file.
#[gpui_kit::test]
fn the_cards_source_opens_the_files_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "z");
    keys(cx, &fx, "ctrl-c");
    go(cx, &fx, &fx.root.join("alpha"));
    let id = active(cx, &fx);
    open_card(cx, &fx).unwrap();
    click(cx, &fx, id, "source");
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let (path, selected) = pane.read_with(cx, |p, _| {
        (p.state.path().to_string(), p.state.selected_entries())
    });
    assert_eq!(path, s(&fx.root));
    assert_eq!(selected, [(s(&fx.root.join("zeta.md")), false)]);
    assert!(!icon(cx, &fx));
}

/// Another program's files show once the window gains focus, unless they
/// are gone; text or an image replacing them takes the icon away.
#[gpui_kit::test]
fn another_programs_files_show_when_the_window_gains_focus(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let refocus = |cx: &mut TestAppContext| {
        gpui_kit::VisualTestContext::from_window(fx.handle, cx).deactivate_window();
        settle(cx, &fx);
        cx.update_window(fx.handle, |_, w, _| w.activate_window())
            .unwrap();
        settle(cx, &fx);
    };
    let outside = fx.root.parent().unwrap().join("outside");
    fx.clipboard
        .replace_externally(vec![s(&outside.join("photo.txt"))]);
    refocus(cx);
    assert!(icon(cx, &fx));
    fx.clipboard.replace_externally(Vec::new());
    refocus(cx);
    assert!(!icon(cx, &fx));
    fx.clipboard
        .replace_externally(vec![s(&outside.join("deleted.txt"))]);
    refocus(cx);
    assert!(!icon(cx, &fx), "nothing there to paste");
}

/// In a split the card stays inside its pane, and once the pane is too narrow
/// for it the icon stands alone.
#[gpui_kit::test]
fn the_card_stays_inside_its_pane(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-c");
    for splits in 0..4 {
        if splits > 0 {
            run(cx, &fx, CommandId::SplitRight);
        }
        go(cx, &fx, &fx.root.join("alpha"));
        let id = fx.ws.read_with(cx, |ws, _| ws.workspace().active_pane());
        let frame = bounds(cx, &fx, &format!("pane-frame-{id}")).unwrap();
        if splits == 3 {
            assert!(f32::from(frame.size.width) < 200.);
            assert_eq!(open_card(cx, &fx), None, "no room in {frame:?}");
            assert!(icon(cx, &fx));
            break;
        }
        open_card(cx, &fx).unwrap();
        for name in ["icon", "card", "source", "dismiss"] {
            let b = part(cx, &fx, name).unwrap();
            assert!(
                b.left() >= frame.left() && b.right() <= frame.right(),
                "{name} {b:?} in {frame:?} after {splits} splits"
            );
        }
    }
}

/// Only the focused pane has the icon; the card is there while the pointer
/// is on either, or between them, and the icon pastes.
#[gpui_kit::test]
fn the_focused_panes_icon_opens_the_card_and_pastes(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let left = active(cx, &fx);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-c");
    go(cx, &fx, &fx.root.join("beta"));
    run(cx, &fx, CommandId::SplitRight);
    let right = active(cx, &fx);
    go(cx, &fx, &fx.root.join("alpha"));
    let has = |cx: &mut TestAppContext, pane: PaneId| {
        bounds(cx, &fx, &format!("clipboard-icon-{pane}")).is_some()
    };
    assert!(has(cx, right) && !has(cx, left));
    run(cx, &fx, CommandId::FocusNextPane);
    assert!(has(cx, left) && !has(cx, right));
    run(cx, &fx, CommandId::FocusNextPane);

    assert_eq!(part(cx, &fx, "card"), None, "closed at first");
    let icon = part(cx, &fx, "icon").unwrap();
    let card = open_card(cx, &fx).expect("open");
    assert!(card.right() < icon.left() && card.bottom() == icon.bottom());
    let between = (card.right() + icon.left()) / 2.;
    for x in [between, card.center().x] {
        hover(cx, &fx, gpui_kit::point(x, icon.center().y));
        assert!(part(cx, &fx, "card").is_some(), "still open at {x:?}");
    }
    let away = card.origin - gpui_kit::point(px(0.), px(60.));
    hover(cx, &fx, away);
    assert_eq!(part(cx, &fx, "card"), None, "closed");

    click(cx, &fx, right, "icon");
    assert!(fx.root.join("alpha/notes.txt").exists(), "pasted");
    assert!(!has(cx, right), "pasted here already");
}

/// A double click in the corner of an unfocused pane: the first click brings
/// the icon under the second, which must paste nothing.
#[gpui_kit::test]
fn a_double_click_that_brings_the_icon_does_not_paste(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-c");
    go(cx, &fx, &fx.root.join("alpha"));
    let at = part(cx, &fx, "icon").unwrap().center();
    run(cx, &fx, CommandId::SplitDown);
    run(cx, &fx, CommandId::FocusNextPane);
    // The icon of the lower pane stood where the lone one's did.
    let lower = fx
        .ws
        .read_with(cx, |ws, _| ws.workspace().active_tab().panes()[1]);
    assert_ne!(active(cx, &fx), lower);
    for click_count in [1, 2] {
        let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
        vcx.simulate_event(gpui_kit::MouseDownEvent {
            position: at,
            button: gpui_kit::MouseButton::Left,
            click_count,
            ..Default::default()
        });
        vcx.simulate_event(gpui_kit::MouseUpEvent {
            position: at,
            button: gpui_kit::MouseButton::Left,
            click_count,
            ..Default::default()
        });
        settle(cx, &fx);
        assert_eq!(active(cx, &fx), lower);
        assert!(part(cx, &fx, "icon").unwrap().contains(&at));
    }
    assert!(!fx.root.join("alpha/notes.txt").exists());
}

/// Moving the focus between panes moves none of their entries: a click that focuses a pane, and the second one of a double
/// click, land on what the user saw there.
#[gpui_kit::test]
fn focusing_a_pane_moves_nothing_in_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for dir in ["alpha", "beta"] {
        for i in 0..120 {
            fs::write(fx.root.join(dir).join(format!("{dir}{i:03}.txt")), "").unwrap();
        }
    }
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-c");
    go(cx, &fx, &fx.root.join("alpha"));
    run(cx, &fx, CommandId::SplitRight);
    go(cx, &fx, &fx.root.join("beta"));
    let drawn = |cx: &mut TestAppContext| {
        cx.update_window(fx.handle, |_, w, _| {
            let mut all: Vec<_> = gpui_kit::base::test_support::snapshots(w)
                .iter()
                .filter_map(|e| Some((e.path().last()?.to_string(), e.bounds())))
                .filter(|(id, _)| id.starts_with("entry-"))
                .map(|(id, b)| (id, format!("{b:?}")))
                .collect();
            all.sort();
            all
        })
        .unwrap()
    };
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        run(cx, &fx, view);
        run(cx, &fx, CommandId::FocusNextPane);
        run(cx, &fx, view);
        let before = drawn(cx);
        assert!(!before.is_empty() && icon(cx, &fx));
        run(cx, &fx, CommandId::FocusNextPane);
        assert_eq!(drawn(cx), before, "{view:?}");
    }
}

#[gpui_kit::test]
fn toasts_stand_clear_of_the_icon_in_every_layout(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-c");
    go(cx, &fx, &fx.root.join("alpha"));
    for layout in ["default", "floating-islands"] {
        for bar in [true, false] {
            cx.update(|cx| {
                AppState::update_settings(cx, |s| {
                    s.layout_theme = layout.into();
                    s.show_status_bar = bar;
                })
            });
            fx.ws.update(cx, |ws, cx| {
                ws.show_toast(ToastKind::Info, "Hello".into(), cx)
            });
            settle(cx, &fx);
            let (toasts, icon) = (
                bounds(cx, &fx, "toasts").unwrap(),
                part(cx, &fx, "icon").unwrap(),
            );
            assert!(
                toasts.bottom() < icon.top() && toasts.bottom() > icon.top() - px(60.),
                "{layout}, status bar {bar}: {toasts:?} {icon:?}"
            );
        }
    }
}

/// In every view, with Folder Peek and without, the last entry scrolls
/// clear of the icon. Details and Tiles still draw behind it; List's columns
/// end above it.
#[gpui_kit::test]
fn the_last_entry_scrolls_clear_of_the_icon(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let many = fx.root.join("alpha");
    for i in 0..400 {
        fs::write(many.join(format!("f{i:03}.txt")), "").unwrap();
    }
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-c");
    go(cx, &fx, &many);
    for (peek, view) in [true, false].into_iter().flat_map(|peek| {
        [
            CommandId::ViewDetails,
            CommandId::ViewList,
            CommandId::ViewTiles,
        ]
        .map(|view| (peek, view))
    }) {
        cx.update(|cx| AppState::update_settings(cx, |s| s.folder_peek = peek));
        run(cx, &fx, view);
        keys(cx, &fx, "ctrl-home");
        let icon = part(cx, &fx, "icon").unwrap();
        let behind = (0..400).any(|i| {
            let path = many.join(format!("f{i:03}.txt"));
            bounds(cx, &fx, &format!("entry-{}", s(&path)))
                .is_some_and(|b| b.top() < icon.bottom() && b.bottom() > icon.center().y)
        });
        assert!(
            behind || (peek && view == CommandId::ViewList),
            "{view:?}, peek {peek}: entries show behind the icon"
        );
        keys(cx, &fx, "ctrl-end");
        let last = format!("entry-{}", s(&many.join("f399.txt")));
        let last = bounds(cx, &fx, &last)
            .unwrap_or_else(|| panic!("{view:?}, peek {peek}: the last entry is drawn"));
        assert!(
            last.bottom() <= icon.top(),
            "{view:?}, peek {peek}: {last:?} {icon:?}"
        );
    }
}

/// So does the last photo of the Images view, which lays out its own rows.
#[gpui_kit::test]
fn the_last_photo_scrolls_clear_of_the_icon(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let many = fx.root.join("alpha");
    for i in 0..60 {
        fs::write(many.join(format!("p{i:02}.png")), "").unwrap();
    }
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-c");
    go(cx, &fx, &many);
    run(cx, &fx, CommandId::ViewImages);
    run(cx, &fx, CommandId::SortByName);
    for key in ["end", "home", "end"] {
        keys(cx, &fx, key);
    }
    let icon = part(cx, &fx, "icon").unwrap();
    let last = format!("entry-{}", s(&many.join("p59.png")));
    let last = bounds(cx, &fx, &last).expect("the last photo is drawn");
    assert!(last.bottom() <= icon.top(), "{last:?} {icon:?}");
}

/// A Cut the system refuses leaves the clipboard as it was, and with it a
/// icon that was dismissed.
#[gpui_kit::test]
fn a_refused_cut_brings_no_dismissed_icon_back(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-c");
    go(cx, &fx, &fx.root.join("alpha"));
    let id = active(cx, &fx);
    open_card(cx, &fx).unwrap();
    click(cx, &fx, id, "dismiss");
    fx.clipboard.refuse_cut(Some("Not the owner"));
    let zeta = vec![s(&fx.root.join("zeta.md"))];
    cx.update(|cx| ui::clipboard::publish(zeta, Op::Cut, cx).detach());
    settle(cx, &fx);
    assert!(!icon(cx, &fx));
}

/// A drag drops on what the icon covers.
#[gpui_kit::test]
fn the_icon_is_away_during_a_drag(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-c");
    go(cx, &fx, &fx.root.join("alpha"));
    let over = part(cx, &fx, "icon").unwrap().center();
    let dragged = ExternalPaths(vec![fx.root.join("zeta.md")].into());
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_event(FileDropEvent::Entered {
        position: over,
        paths: dragged,
    });
    settle(cx, &fx);
    assert!(!icon(cx, &fx));
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_event(FileDropEvent::Submit { position: over });
    settle(cx, &fx);
    assert!(fx.root.join("alpha/zeta.md").exists());
    assert!(icon(cx, &fx));
}

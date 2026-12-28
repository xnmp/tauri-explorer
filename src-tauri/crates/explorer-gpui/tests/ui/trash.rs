//! Delete-to-trash and the Recycle Bin against the real platform backend
//! (#2022, #2028): a real XDG trash under a private `XDG_DATA_HOME`, real
//! temp dirs, the shell's views driven by simulated input. Each test
//! asserts what the user sees and what is on disk.
//!
//! The platform's trash work runs on the shell's Tokio runtime, off GPUI's
//! test scheduler, so these tests wait for outcomes with a bounded poll
//! ([`wait_for`]) instead of `run_until_parked` alone.
//!
//! Linux only: elsewhere the platform trashes through the OS (Finder, the
//! Recycle Bin), which a private `XDG_DATA_HOME` does not redirect.
#![cfg(target_os = "linux")]

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::model::trash::TrashEntry;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::{AppState, BlockingPool};
use explorer_gpui::ui::pane::{PaneEvent, ToastKind};
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext,
    WindowBounds, WindowOptions,
};
use tempfile::TempDir;

use common::sandbox::home_trash;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    watcher: ManualWatcher,
    /// Held to the end: the tests take the one trash in turn.
    _serial: MutexGuard<'static, ()>,
}

/// The binary's tests share one trash (the process's `XDG_DATA_HOME`), so
/// they run one at a time, each on an empty trash: another test's rows,
/// trashed under the same names in the same second, would sit between a
/// test's own and push them out of view.
fn take_the_trash() -> MutexGuard<'static, ()> {
    static TRASH: Mutex<()> = Mutex::new(());
    let turn = TRASH
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _ = fs::remove_dir_all(home_trash());
    turn
}

/// The sandbox's listing (its private trash, `common::sandbox`) narrowed to
/// the items trashed from `root`, so an empty bin is empty whatever another
/// test left. Restore and purge still go through the ID registry the
/// listing filled.
fn own_items_only(root: PathBuf) -> explorer_gpui::ui::file_actions::TrashLister {
    let sandbox = explorer_gpui::ui::file_actions::default_trash_lister();
    Rc::new(move || {
        let (listed, root) = (sandbox(), root.clone());
        Box::pin(async move {
            let mut listing = listed.await?;
            listing.entries.retain(|e| {
                e.original_path
                    .as_deref()
                    .is_some_and(|p| Path::new(p).starts_with(&root))
            });
            Ok(listing)
        })
    })
}

fn s(p: &Path) -> String {
    common::wire(p)
}

/// root/{alpha/, notes.txt, zeta.md}, made like any suite's fixture: the
/// shared sandbox (`tests/common/sandbox.rs`) keeps it on the private data
/// home's filesystem, so its trash is the private home trash.
fn fixture(cx: &mut TestAppContext) -> Fixture {
    let serial = take_the_trash();
    let dir = tempfile::Builder::new().prefix("files").tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("alpha")).unwrap();
    fs::write(root.join("alpha/inner.txt"), "inner").unwrap();
    fs::write(root.join("notes.txt"), "notes").unwrap();
    fs::write(root.join("zeta.md"), "# zeta").unwrap();
    // The platform's trash work wakes GPUI's scheduler from its own threads.
    cx.executor().allow_parking();
    let start = s(&root);
    let watcher = ManualWatcher::default();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.settings.confirm_delete = true;
        state.settings.new_tab_home = false;
        state.blocking = BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        state.trash_lister = own_items_only(root.clone());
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
        root,
        handle,
        ws,
        watcher,
        _serial: serial,
    };
    settle(cx, &fx);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

/// Settles until `done` holds, for up to 10 s of real time.
fn wait_for(
    cx: &mut TestAppContext,
    fx: &Fixture,
    what: &str,
    mut done: impl FnMut(&mut TestAppContext, &Fixture) -> bool,
) {
    for _ in 0..1000 {
        settle(cx, fx);
        if done(cx, fx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {what}");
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

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run::keys(id));
    settle(cx, fx);
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: String) {
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    settle(cx, fx);
}

/// Confirms the open dialog with Enter. OK closes it with an exit
/// animation and gives focus back when that ends, so fake time moves past it.
fn confirm(cx: &mut TestAppContext, fx: &Fixture) {
    press(cx, fx, "enter");
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx, fx);
}

fn has_dialog(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    cx.update_window(fx.handle, |_, w, cx| {
        explorer_gpui::ui::modal::is_open(w, cx)
    })
    .unwrap()
}

fn rendered(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> bool {
    let id = id.to_string();
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).is_some())
        .unwrap()
}

/// Selects the file-list row for `path` with a click.
fn select_file(cx: &mut TestAppContext, fx: &Fixture, path: &Path) {
    click(cx, fx, format!("entry-{}", s(path)));
}

/// The bin entries this test trashed (the listing also holds whatever other
/// tests in this binary, or other mounts' trashes, contain).
fn bin_entries(cx: &mut TestAppContext, fx: &Fixture) -> Vec<TrashEntry> {
    let root = s(&fx.root);
    fx.ws.read_with(cx, |ws, cx| {
        let pane = ws.active_pane().read(cx);
        if !pane.in_bin() {
            return Vec::new();
        }
        pane.bin_entries()
            .into_iter()
            .filter(|e| {
                e.original_path
                    .as_deref()
                    .is_some_and(|p| p.starts_with(&root))
            })
            .collect()
    })
}

fn names_in_bin(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let mut names: Vec<String> = bin_entries(cx, fx).into_iter().map(|e| e.name).collect();
    names.sort();
    names
}

fn listed(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    fx.ws.read_with(cx, |ws, cx| {
        let st = &ws.active_pane().read(cx).state;
        (0..st.len())
            .map(|i| explorer_gpui::domain::paths::basename(&st.path_at(i)).to_string())
            .collect()
    })
}

type Toasts = Rc<std::cell::RefCell<Vec<(ToastKind, String)>>>;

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

/// Trashes `path` through the file list (Delete, then the confirmation),
/// and waits until it has left its folder.
fn trash(cx: &mut TestAppContext, fx: &Fixture, path: &Path) {
    select_file(cx, fx, path);
    keys(cx, fx, "delete");
    assert!(has_dialog(cx, fx), "Delete asks first");
    confirm(cx, fx);
    let name = explorer_gpui::domain::paths::basename(&s(path)).to_string();
    let path = path.to_path_buf();
    // Gone from disk, and from the listing the delete's completion reloads.
    wait_for(cx, fx, "the item to leave its folder", move |cx, fx| {
        !path.exists() && !listed(cx, fx).contains(&name)
    });
}

fn open_bin(cx: &mut TestAppContext, fx: &Fixture, expect: usize) {
    run(cx, fx, CommandId::OpenRecycleBin);
    wait_for(cx, fx, "the bin to list the trashed items", |cx, fx| {
        bin_entries(cx, fx).len() == expect
    });
}

/// A bin row is a file-list row whose path is `trash://<id>`.
fn bin_row(entry: &TrashEntry) -> String {
    format!("entry-trash://{}", entry.id)
}

/// The active pane's element id (its box is the file list's, `.file-list`).
fn pane_scope(cx: &mut TestAppContext, fx: &Fixture) -> String {
    fx.ws.read_with(cx, |ws, cx| {
        format!("pane-{}", ws.active_pane().read(cx).id)
    })
}

/// How many rows the active pane has selected.
fn selected_count(cx: &mut TestAppContext, fx: &Fixture) -> usize {
    fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).state.selection_counts().total()
    })
}

/// The open menu's row index for the row that reads `label`.
fn menu_row(cx: &mut TestAppContext, fx: &Fixture, label: &str) -> usize {
    let want = gpui_kit::ElementId::from(gpui_kit::SharedString::from("popup-menu"));
    let row = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| t.path().contains(&want) && t.text() == label)
                .find_map(|t| {
                    t.path().iter().rev().find_map(|id| match id {
                        gpui_kit::ElementId::NamedInteger(name, ix)
                            if name.as_ref() == "menu-row" =>
                        {
                            Some(*ix as usize)
                        }
                        _ => None,
                    })
                })
        })
        .unwrap()
        .unwrap_or_else(|| panic!("a {label} row"));
    row
}

/// Clicks the open menu's row that reads `label`.
fn choose(cx: &mut TestAppContext, fx: &Fixture, label: &str) {
    let row = menu_row(cx, fx, label);
    cx.update_window(fx.handle, |_, w, cx| w.within("popup-menu").click(row, cx))
        .unwrap();
    settle(cx, fx);
}

/// The bin's background menu (`ContextMenu.svelte` with `inTrash` and no
/// selection, PX6-N9): the file list's View section, then the Trash's
/// "Open in System File Manager".
const BIN_BACKGROUND: [&str; 8] = [
    "VIEW",
    "Details",
    "List",
    "Tiles",
    "Images",
    "Show hidden files",
    "Empty Trash\u{2026}",
    "Open in System File Manager",
];

/// Restores `entry` through its row's menu (`trash.restore`).
fn restore(cx: &mut TestAppContext, fx: &Fixture, entry: &TrashEntry) {
    cx.update_window(fx.handle, |_, w, cx| w.right_click(bin_row(entry), cx))
        .unwrap();
    settle(cx, fx);
    choose(cx, fx, "Restore");
}

/// The Recycle Bin has no watcher (R:state-09): opening it lets go of the
/// folder the pane was watching, and leaving it watches the folder again
/// (PV-a2 review round 3).
#[gpui_kit::test]
fn the_bin_lets_go_of_the_folders_watch(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    assert_eq!(fx.watcher.live(&fx.root), 1, "the folder is watched");
    run(cx, &fx, CommandId::OpenRecycleBin);
    assert_eq!(fx.watcher.live(&fx.root), 0, "the bin holds no watch");
    run(cx, &fx, CommandId::GoBack);
    wait_for(cx, &fx, "the folder to be watched again", |_, fx| {
        fx.watcher.live(&fx.root) == 1
    });
}

/// The guard for `docs/lessons/2022-gpui-tests-trash-topdir.md`: a
/// fixture made like every suite's (plain `tempfile`) and trashed through
/// the shell lands in the sandbox's private home trash, and no trash outside
/// the sandbox (the user's own, the topdir trash of the fixture's volume or
/// of `/tmp`'s) names it.
#[gpui_kit::test]
fn a_trashed_fixture_lands_in_the_private_home_trash_only(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    trash(cx, &fx, &fx.root.join("zeta.md"));
    common::sandbox::assert_trashed_privately(&fx.root);
}

/// Delete moves the item into the XDG trash (not `remove`), with a
/// `.trashinfo` naming its origin, and the Recycle Bin lists it with that
/// origin (L:863, L:739). Restore puts the same bytes back where they were.
#[gpui_kit::test]
fn delete_trashes_the_item_and_the_bin_lists_and_restores_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let notes = fx.root.join("notes.txt");
    trash(cx, &fx, &notes);
    let info = fs::read_dir(home_trash().join("info"))
        .unwrap()
        .filter_map(|e| fs::read_to_string(e.unwrap().path()).ok())
        .find(|text| text.contains(&s(&notes)));
    assert!(info.is_some(), "a .trashinfo records the original path");
    wait_for(cx, &fx, "the listing to drop it", |cx, fx| {
        listed(cx, fx) == ["alpha", "zeta.md"]
    });

    open_bin(cx, &fx, 1);
    let entry = bin_entries(cx, &fx).remove(0);
    assert_eq!(entry.name, "notes.txt");
    assert!(rendered(cx, &fx, &bin_row(&entry)), "the row is painted");
    let painted: Vec<String> = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .map(|t| t.text().to_string())
                .collect()
        })
        .unwrap();
    assert!(
        painted.contains(&s(&fx.root)),
        "the row shows the original folder: {painted:?}"
    );

    restore(cx, &fx, &entry);
    wait_for(cx, &fx, "the restore", |cx, fx| {
        notes.exists() && bin_entries(cx, fx).is_empty()
    });
    assert_eq!(fs::read_to_string(&notes).unwrap(), "notes");
}

/// Restore never overwrites: an item whose original name is taken again
/// stays in the bin, the new file is untouched, and the user is told why
/// (A:052, `097169015`).
#[gpui_kit::test]
fn restore_refuses_an_occupied_destination(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let notes = fx.root.join("notes.txt");
    trash(cx, &fx, &notes);
    fs::write(&notes, "a new notes file").unwrap();
    open_bin(cx, &fx, 1);
    let toasts = record_toasts(cx, &fx);
    let entry = bin_entries(cx, &fx).remove(0);
    restore(cx, &fx, &entry);
    wait_for(cx, &fx, "the refusal", |_, _| !toasts.borrow().is_empty());
    let (kind, message) = toasts.borrow()[0].clone();
    assert_eq!(kind, ToastKind::Error, "{message}");
    assert!(message.contains("notes.txt"), "{message}");
    assert_eq!(fs::read_to_string(&notes).unwrap(), "a new notes file");
    // The bin lists it again after the attempt, still there.
    wait_for(cx, &fx, "the bin to relist", |cx, fx| {
        names_in_bin(cx, fx) == ["notes.txt"]
    });
}

/// Delete in the bin asks, then removes the trashed payload and its record
/// by ID; Escape leaves it (L:546, `c0ea4a86a`).
#[gpui_kit::test]
fn deleting_from_the_bin_asks_then_purges_the_payload(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    trash(cx, &fx, &alpha);
    open_bin(cx, &fx, 1);
    let entry = bin_entries(cx, &fx).remove(0);
    assert_eq!((entry.name.as_str(), entry.kind), ("alpha", "directory"));
    click(cx, &fx, bin_row(&entry));
    keys(cx, &fx, "delete");
    assert!(has_dialog(cx, &fx), "purging asks first");
    press(cx, &fx, "escape");
    assert_eq!(names_in_bin(cx, &fx), ["alpha"]);
    keys(cx, &fx, "delete");
    confirm(cx, &fx);
    wait_for(cx, &fx, "the purge", |cx, fx| {
        bin_entries(cx, fx).is_empty()
    });
    let leftover = fs::read_dir(home_trash().join("files"))
        .unwrap()
        .filter_map(|e| e.ok())
        .any(|e| fs::read_to_string(e.path().join("inner.txt")).is_ok_and(|t| t == "inner"));
    assert!(!leftover, "the trashed folder is gone from Trash/files");
    assert!(!alpha.exists(), "and was not restored");
}

/// File commands do nothing inside the bin: nothing can be created in or
/// pasted into the trash, and a `trash://` location never becomes a
/// relative `trash:` folder (L:863).
#[gpui_kit::test]
fn file_commands_cannot_write_into_the_bin(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // A file on the clipboard, then the bin with an item selected.
    select_file(cx, &fx, &fx.root.join("notes.txt"));
    keys(cx, &fx, "ctrl-c");
    trash(cx, &fx, &fx.root.join("zeta.md"));
    open_bin(cx, &fx, 1);
    let entry = bin_entries(cx, &fx).remove(0);
    click(cx, &fx, bin_row(&entry));
    let toasts = record_toasts(cx, &fx);
    for id in [
        CommandId::Paste,
        CommandId::NewFolder,
        CommandId::NewFile,
        CommandId::Rename,
    ] {
        run(cx, &fx, id);
    }
    keys(cx, &fx, "enter");
    assert_eq!(names_in_bin(cx, &fx), ["zeta.md"]);
    let errors: Vec<String> = toasts
        .borrow()
        .iter()
        .filter(|(kind, _)| *kind == ToastKind::Error)
        .map(|(_, m)| m.clone())
        .collect();
    assert!(
        errors.is_empty(),
        "the commands are not attempted: {errors:?}"
    );
    let cwd = std::env::current_dir().unwrap();
    assert!(
        !cwd.join("trash:").exists(),
        "no relative `trash:` folder was created in {cwd:?}"
    );
}

fn selected(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    fx.ws.read_with(cx, |ws, cx| {
        let paths = ws.active_pane().read(cx).state.selected_paths();
        let name = |p: &String| explorer_gpui::domain::paths::basename(p).to_string();
        paths.iter().map(name).collect()
    })
}

/// A fresh profile's Delete, over four more pictures.
fn with_pictures(cx: &mut TestAppContext) -> Fixture {
    let fx = fixture(cx);
    let fresh = explorer_gpui::domain::settings::Settings::default().confirm_delete;
    cx.update(|cx| AppState::update_settings(cx, |s| s.confirm_delete = fresh));
    for name in ["b", "c", "d", "e"] {
        image::RgbaImage::new(4, 4)
            .save(fx.root.join(format!("{name}.png")))
            .unwrap();
    }
    refresh(cx, &fx);
    fx
}

fn refresh(cx: &mut TestAppContext, fx: &Fixture) {
    run(cx, fx, CommandId::Refresh);
}

/// Presses Delete and waits until the listing lacks `gone`.
fn delete_now(cx: &mut TestAppContext, fx: &Fixture, gone: &[String]) {
    keys(cx, fx, "delete");
    assert!(!has_dialog(cx, fx), "a fresh profile does not ask");
    wait_for(cx, fx, "the delete", |cx, fx| {
        let left = listed(cx, fx);
        gone.iter().all(|g| !left.contains(g))
    });
}

/// #2491, #2497: Delete trashes at once and the next file is selected, so
/// it clears a folder without the arrows, in every view; the last one's
/// place is the one before, and Undo selects what it restored.
#[gpui_kit::test]
fn delete_moves_on_to_the_next_file(cx: &mut TestAppContext) {
    let fx = with_pictures(cx);
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
        CommandId::ViewImages,
    ] {
        run(cx, &fx, view);
        let before = listed(cx, &fx);
        assert_eq!(before[0], "alpha", "{view:?}");
        select_file(cx, &fx, &fx.root.join(&before[1]));
        for i in 1..3 {
            assert_eq!(selected(cx, &fx), before[i..=i], "{view:?}");
            delete_now(cx, &fx, &before[i..=i]);
        }
        assert_eq!(selected(cx, &fx), before[3..=3], "{view:?}");
        // The arrows go on from there, not from the top.
        keys(cx, &fx, "right down");
        assert_ne!(selected(cx, &fx), before[..1], "{view:?}");
        let last = before.last().unwrap();
        select_file(cx, &fx, &fx.root.join(last));
        delete_now(cx, &fx, std::slice::from_ref(last));
        assert_eq!(
            selected(cx, &fx),
            before[before.len() - 2..before.len() - 1],
            "{view:?}: the last one"
        );
        for restored in [last, &before[2], &before[1]] {
            keys(cx, &fx, "ctrl-z");
            wait_for(cx, &fx, "the undo", |cx, fx| {
                selected(cx, fx) == std::slice::from_ref(restored)
            });
        }
        assert_eq!(listed(cx, &fx), before, "{view:?}");
    }
}

/// Several at once, in an expanded folder, the only file, and a selection
/// changed while the delete runs.
#[gpui_kit::test]
fn a_delete_leaves_the_selection_where_it_belongs(cx: &mut TestAppContext) {
    let fx = with_pictures(cx);
    let name = |n: &str| n.to_string();
    let select = |cx: &mut TestAppContext, names: &[&str]| {
        let paths: Vec<String> = names.iter().map(|n| s(&fx.root.join(n))).collect();
        fx.ws.update(cx, |ws, cx| {
            ws.active_pane()
                .update(cx, |p, _| p.state.selection.select_paths(paths))
        });
        settle(cx, &fx);
    };
    select(cx, &["b.png", "d.png"]);
    delete_now(cx, &fx, &[name("b.png"), name("d.png")]);
    assert_eq!(selected(cx, &fx), ["e.png"]);
    // An arrow pressed before the delete has finished wins.
    select(cx, &["c.png"]);
    let queue = cx.read(|cx| AppState::get(cx).transfers.clone());
    let held = queue.try_lock().expect("nothing else is running");
    keys(cx, &fx, "delete down down");
    assert_eq!(selected(cx, &fx), ["notes.txt"]);
    drop(held);
    wait_for(cx, &fx, "the delete", |cx, fx| {
        !listed(cx, fx).contains(&"c.png".to_string())
    });
    assert_eq!(selected(cx, &fx), ["notes.txt"]);
    // In an expanded folder, and the only file there.
    let alpha = s(&fx.root.join("alpha"));
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane()
            .update(cx, |p, cx| p.toggle_peek(&alpha, cx))
    });
    wait_for(cx, &fx, "the peek", |cx, fx| {
        listed(cx, fx).contains(&"inner.txt".to_string())
    });
    select(cx, &["alpha/inner.txt"]);
    delete_now(cx, &fx, &[name("inner.txt")]);
    assert_eq!(selected(cx, &fx), ["e.png"]);
    // Nothing left: nothing selected, and Delete does nothing.
    select(cx, &["alpha", "e.png", "notes.txt", "zeta.md"]);
    keys(cx, &fx, "delete");
    wait_for(cx, &fx, "an empty folder", |cx, fx| {
        listed(cx, fx).is_empty()
    });
    assert!(selected(cx, &fx).is_empty());
}

/// #2491: in the large preview Delete removes the file shown and shows the
/// next; after the last one it closes. A confirmation, where it is on,
/// gives the keyboard back to the preview.
#[gpui_kit::test]
fn delete_in_the_large_preview_shows_the_next_file(cx: &mut TestAppContext) {
    let fx = with_pictures(cx);
    let shown = |cx: &mut TestAppContext| {
        fx.ws.read_with(cx, |ws, cx| {
            let preview = ws.preview().read(cx);
            let subject = preview.subject().map(|s| s.path.clone());
            (preview.is_fullscreen())
                .then(|| explorer_gpui::domain::paths::basename(&subject.unwrap()).to_string())
        })
    };
    select_file(cx, &fx, &fx.root.join("b.png"));
    keys(cx, &fx, "ctrl-enter");
    let files = ["b.png", "c.png", "d.png", "e.png", "notes.txt", "zeta.md"];
    for (i, file) in files.iter().enumerate() {
        assert_eq!(shown(cx).as_deref(), Some(*file));
        let asks = i % 2 == 1;
        cx.update(|cx| AppState::update_settings(cx, |s| s.confirm_delete = asks));
        keys(cx, &fx, "delete");
        assert_eq!(has_dialog(cx, &fx), asks, "{file}");
        if asks {
            confirm(cx, &fx);
        }
        wait_for(cx, &fx, "the delete", |cx, fx| {
            !listed(cx, fx).contains(&file.to_string())
        });
    }
    assert_eq!(shown(cx), None, "no file is left");
    assert_eq!(listed(cx, &fx), ["alpha"]);
    // The list has the keyboard again.
    assert_eq!(selected(cx, &fx), ["alpha"]);
    keys(cx, &fx, "enter");
    wait_for(cx, &fx, "alpha to open", |cx, fx| {
        listed(cx, fx) == ["inner.txt"]
    });
}

/// Shift+Delete removes the item for good through the platform's
/// identity-checked delete: nothing lands in the trash (L:1508).
#[gpui_kit::test]
fn permanent_delete_skips_the_trash(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let zeta = fx.root.join("zeta.md");
    select_file(cx, &fx, &zeta);
    keys(cx, &fx, "shift-delete");
    assert!(has_dialog(cx, &fx));
    confirm(cx, &fx);
    let gone = zeta.clone();
    wait_for(cx, &fx, "the delete", move |_, _| !gone.exists());
    wait_for(cx, &fx, "the listing", |cx, fx| {
        listed(cx, fx) == ["alpha", "notes.txt"]
    });
    let info_dir = home_trash().join("info");
    let recorded = fs::read_dir(&info_dir)
        .into_iter()
        .flatten()
        .filter_map(|e| fs::read_to_string(e.unwrap().path()).ok())
        .any(|text| text.contains(&s(&zeta)));
    assert!(!recorded, "a permanent delete writes no trash record");
}

/// The delete confirmation has Cancel and Delete buttons, not only keys
/// (`DeleteDialog.svelte`): Cancel leaves the file, Delete trashes it.
#[gpui_kit::test]
fn the_delete_dialog_buttons_cancel_and_confirm(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let notes = fx.root.join("notes.txt");
    select_file(cx, &fx, &notes);
    keys(cx, &fx, "delete");
    assert!(rendered(cx, &fx, "confirm-ok") && rendered(cx, &fx, "confirm-cancel"));
    click(cx, &fx, "confirm-cancel".into());
    assert!(!has_dialog(cx, &fx), "Cancel closes the dialog");
    assert!(notes.exists(), "and deletes nothing");
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx, &fx);
    select_file(cx, &fx, &notes);
    keys(cx, &fx, "delete");
    click(cx, &fx, "confirm-ok".into());
    let gone = notes.clone();
    wait_for(cx, &fx, "the delete", move |_, _| !gone.exists());
}

/// `644c8390e`: the delete runs off the UI thread: the confirming key
/// returns before the disk changes, and the trash work completes after.
#[gpui_kit::test]
fn a_delete_runs_off_the_ui_thread(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let zeta = fx.root.join("zeta.md");
    select_file(cx, &fx, &zeta);
    keys(cx, &fx, "delete");
    cx.update_window(fx.handle, |_, w, cx| w.press("enter", cx))
        .unwrap();
    assert!(
        zeta.exists(),
        "the key handler did not delete on the UI thread"
    );
    let gone = zeta.clone();
    wait_for(cx, &fx, "the delete", move |_, _| !gone.exists());
    common::sandbox::assert_trashed_privately(&fx.root);
}

/// A:044, `48a999321`, A:045, `f47f110a1`, L:1919: Delete closes its
/// dialog the moment it is confirmed and the trash work runs behind it,
/// reporting in a toast that names the platform's trash ("trash" here,
/// "Recycle Bin" on Windows). It deletes what the dialog asked about, even
/// if the selection changed while the dialog was open.
#[gpui_kit::test]
fn a_confirmed_delete_closes_at_once_and_trashes_what_it_asked_about(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let (notes, zeta) = (fx.root.join("notes.txt"), fx.root.join("zeta.md"));
    let toasts = record_toasts(cx, &fx);
    select_file(cx, &fx, &zeta);
    keys(cx, &fx, "delete");
    assert!(has_dialog(cx, &fx));
    // The selection changes behind the dialog.
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |p, _| p.state.select_all())
    });
    // Hold the file-mutation queue, so the delete cannot finish yet.
    let queue = cx.read(|cx| AppState::get(cx).transfers.clone());
    let held = queue.try_lock().expect("nothing else is running");
    press(cx, &fx, "enter");
    assert!(!has_dialog(cx, &fx), "the dialog closed on confirm");
    assert!(zeta.exists(), "while the delete is still waiting its turn");
    drop(held);
    let gone = zeta.clone();
    wait_for(cx, &fx, "the delete", move |_, _| !gone.exists());
    wait_for(cx, &fx, "its toast", |_, _| !toasts.borrow().is_empty());
    common::sandbox::assert_trashed_privately(&fx.root);
    assert!(notes.exists(), "the later selection was not deleted");
    assert!(fx.root.join("alpha").exists());
    let trash = if cfg!(windows) {
        "Recycle Bin"
    } else {
        "trash"
    };
    assert_eq!(
        toasts.borrow()[0],
        (ToastKind::Success, format!("Moved to {trash}: zeta.md"))
    );
}

/// PX6-N10: the WebView draws the bin as its file list in the pane's view
/// mode (`state/trash-location.ts`): Details with "Date deleted" and
/// "Original location" headers over each row's name and origin folder
/// (`DetailsView.svelte`, `FileItem.svelte`), then List and Tiles, each
/// holding the file list's layout invariants at 100% and 150%.
#[gpui_kit::test]
fn the_bin_is_the_file_list_in_every_view(cx: &mut TestAppContext) {
    use explorer_gpui::domain::commands::CommandId::{ViewDetails, ViewList, ViewTiles};
    let fx = fixture(cx);
    trash(cx, &fx, &fx.root.join("notes.txt"));
    trash(cx, &fx, &fx.root.join("alpha"));
    open_bin(cx, &fx, 2);
    let texts = |cx: &mut TestAppContext| -> Vec<String> {
        cx.update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .map(|t| t.text().to_string())
                .collect()
        })
        .unwrap()
    };
    let painted = texts(cx);
    for want in ["DATE DELETED", "ORIGINAL LOCATION", "notes.txt", "alpha"] {
        assert!(painted.iter().any(|t| t == want), "{want} in {painted:?}");
    }
    assert!(!rendered(cx, &fx, "bin-header"), "no bin table");
    for entry in bin_entries(cx, &fx) {
        assert!(
            rendered(cx, &fx, &bin_row(&entry)),
            "{} is a file row",
            entry.name
        );
    }
    for (view, id) in [
        (ViewDetails, "Details"),
        (ViewList, "List"),
        (ViewTiles, "Tiles"),
    ] {
        run(cx, &fx, view);
        for zoom in [100u32, 150] {
            cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
            settle(cx, &fx);
            let surface = cx
                .update_window(fx.handle, |_, w, cx| {
                    let pane = fx.ws.read(cx).active_pane();
                    common::layout::pane_surface(w, pane.read(cx), cx)
                })
                .unwrap();
            common::layout::assert_clean(&surface, &format!("bin in {id} at {zoom}%"));
            for entry in bin_entries(cx, &fx) {
                assert!(
                    rendered(cx, &fx, &bin_row(&entry)),
                    "{id} {zoom}%: {} drawn",
                    entry.name
                );
            }
            assert!(
                texts(cx).iter().any(|t| t == "notes.txt"),
                "{id} {zoom}%: the row is named, not its ID"
            );
        }
    }
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 100.));
    settle(cx, &fx);
}

/// KIT-C1-R1, PX6-N10: an empty bin shows the file list's empty state,
/// "The Trash is empty" (`trashText`) over the Go back pill, which goes
/// back to the folder the bin was opened from.
#[gpui_kit::test]
fn an_empty_bin_shows_the_trash_empty_state_and_goes_back(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenRecycleBin);
    wait_for(cx, &fx, "the empty bin", |cx, fx| {
        rendered(cx, fx, "empty-state")
    });
    let painted: Vec<String> = texts_in(cx, &fx, "empty-state");
    assert_eq!(painted, ["The Trash is empty", "Go back"]);
    assert!(!rendered(cx, &fx, "bin"), "no bin table");
    click(cx, &fx, "go-back".into());
    wait_for(cx, &fx, "the folder again", |cx, fx| {
        listed(cx, fx) == ["alpha", "notes.txt", "zeta.md"]
    });
}

/// The status bar counts the bin's items and selection, not the empty
/// listing behind it.
#[gpui_kit::test]
fn the_status_bar_counts_the_bin(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    trash(cx, &fx, &fx.root.join("notes.txt"));
    open_bin(cx, &fx, 1);
    let shown = |cx: &mut TestAppContext| -> Vec<String> {
        cx.update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .map(|t| t.text().to_string())
                .collect()
        })
        .unwrap()
    };
    let total = fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).bin_entries().len());
    let want = if total == 1 {
        "1 item".to_string()
    } else {
        format!("{total} items")
    };
    let texts = shown(cx);
    assert!(
        texts.iter().any(|t| t.starts_with(&want)),
        "{want} in {texts:?}"
    );
}

/// Toasts on screen, from any pane.
fn ws_toasts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<(ToastKind, String)> {
    fx.ws.read_with(cx, |ws, _| ws.toasts())
}

/// Drags `from` (a bin row) to near the start of `to`: a Details row is as
/// wide as its grid, which can reach under the pane beside it.
fn drag_row(cx: &mut TestAppContext, fx: &Fixture, from: String, to: String) {
    cx.update_window(fx.handle, |_, w, cx| {
        let (a, b) = (w.find(from).bounds(), w.find(to).bounds());
        // Details rows are as wide as their columns, wider than a half
        // pane: press on the name, as a user would.
        let start = gpui_kit::point(a.origin.x + gpui_kit::px(40.), a.center().y);
        let end = gpui_kit::point(b.origin.x + gpui_kit::px(40.), b.center().y);
        w.drag(start, end, cx);
    })
    .unwrap();
    settle(cx, fx);
}

/// Dragging a selected bin row carries every selected item.
#[gpui_kit::test]
fn dragging_a_selected_bin_row_restores_the_whole_selection(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    trash(cx, &fx, &fx.root.join("notes.txt"));
    trash(cx, &fx, &fx.root.join("zeta.md"));
    keys(cx, &fx, "ctrl-shift-d");
    open_bin(cx, &fx, 2);
    let row = bin_row(&bin_entries(cx, &fx)[0]);
    keys(cx, &fx, "ctrl-a");
    let alpha = fx.root.join("alpha");
    drag_row(cx, &fx, row, format!("entry-{}", s(&alpha)));
    assert!(alpha.join("notes.txt").exists());
    assert!(alpha.join("zeta.md").exists());
    assert_eq!(bin_entries(cx, &fx).len(), 0);
}

/// `trash-drag-restore.spec.ts` (#1554, L:1554): bin rows dragged onto a
/// folder in another pane restore into that folder by ID (never a move by
/// path); an occupied name is refused and the item stays in the bin.
#[gpui_kit::test]
fn dragging_bin_rows_onto_a_folder_restores_them_there(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let notes = fx.root.join("notes.txt");
    let zeta = fx.root.join("zeta.md");
    trash(cx, &fx, &notes);
    trash(cx, &fx, &zeta);
    keys(cx, &fx, "ctrl-shift-d");
    open_bin(cx, &fx, 2);
    let alpha = fx.root.join("alpha");
    // An occupied name first: zeta.md already exists in alpha.
    fs::write(alpha.join("zeta.md"), "already here").unwrap();
    let entries = bin_entries(cx, &fx);
    let zeta_entry = entries
        .iter()
        .find(|e| e.name == "zeta.md")
        .unwrap()
        .clone();
    let notes_entry = entries
        .iter()
        .find(|e| e.name == "notes.txt")
        .unwrap()
        .clone();
    let target = format!("entry-{}", s(&alpha));
    drag_row(cx, &fx, bin_row(&zeta_entry), target.clone());
    assert_eq!(
        fs::read_to_string(alpha.join("zeta.md")).unwrap(),
        "already here"
    );
    assert!(
        ws_toasts(cx, &fx)
            .iter()
            .any(|(k, m)| *k == ToastKind::Error
                && m.starts_with("Could not restore 1 item: zeta.md")),
        "{:?}",
        ws_toasts(cx, &fx)
    );
    assert_eq!(
        bin_entries(cx, &fx).len(),
        2,
        "the refused item stays in the bin"
    );

    drag_row(cx, &fx, bin_row(&notes_entry), target.clone());
    assert_eq!(
        fs::read_to_string(alpha.join("notes.txt")).unwrap(),
        "notes"
    );
    assert!(
        !notes.exists(),
        "restored into the drop target, not its origin"
    );
    wait_for(cx, &fx, "the bin to drop it", |cx, fx| {
        bin_entries(cx, fx).len() == 1
    });
    let restored = format!("Restored notes.txt to {}", s(&alpha.join("notes.txt")));
    assert!(
        ws_toasts(cx, &fx)
            .iter()
            .any(|(k, m)| *k == ToastKind::Success && *m == restored),
        "{:?}",
        ws_toasts(cx, &fx)
    );
}

fn pointer(cx: &mut TestAppContext, fx: &Fixture, event: gpui_kit::PlatformInput) {
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(event, cx);
    })
    .unwrap();
    settle(cx, fx);
}

fn held(at: gpui_kit::Point<gpui_kit::Pixels>) -> gpui_kit::PlatformInput {
    use gpui_kit::InputEvent as _;
    gpui_kit::MouseMoveEvent {
        position: at,
        pressed_button: Some(gpui_kit::MouseButton::Left),
        modifiers: gpui_kit::Modifiers::default(),
    }
    .to_platform_input()
}

fn centre_of(
    cx: &mut TestAppContext,
    fx: &Fixture,
    id: String,
) -> gpui_kit::Point<gpui_kit::Pixels> {
    cx.update_window(fx.handle, |_, w, _| w.find(id).bounds().center())
        .unwrap()
}

/// `folder-peek-spring-load.spec.ts` with a Recycle Bin restore drag (the
/// WebView's pointer drag feeds `springHover` whatever it carries): held
/// over a folder in the other pane for 600ms it springs that folder's peek
/// open, and a drop on a row inside the peek restores into the folder.
#[gpui_kit::test]
fn a_bin_restore_drag_springs_a_folder_open_and_restores_into_it(cx: &mut TestAppContext) {
    use gpui_kit::InputEvent as _;
    let fx = fixture(cx);
    let notes = fx.root.join("notes.txt");
    trash(cx, &fx, &notes);
    keys(cx, &fx, "ctrl-shift-d");
    open_bin(cx, &fx, 1);
    let alpha = fx.root.join("alpha");
    let entry = bin_entries(cx, &fx)[0].clone();
    // On the row's name: a Details row is wider than a half pane.
    let from = centre_of(cx, &fx, bin_row(&entry));
    let from = cx
        .update_window(fx.handle, |_, w, _| {
            w.find(bin_row(&entry)).bounds().origin.x
        })
        .map(|left| gpui_kit::point(left + gpui_kit::px(40.), from.y))
        .unwrap();
    let over = centre_of(cx, &fx, format!("entry-{}", s(&alpha)));
    let over = gpui_kit::point(over.x - gpui_kit::px(60.), over.y);
    pointer(
        cx,
        &fx,
        gpui_kit::MouseDownEvent {
            button: gpui_kit::MouseButton::Left,
            position: from,
            modifiers: gpui_kit::Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    for step in 1..=6 {
        let f = step as f32 / 6.0;
        pointer(
            cx,
            &fx,
            held(gpui_kit::point(
                from.x + (over.x - from.x) * f,
                from.y + (over.y - from.y) * f,
            )),
        );
    }
    cx.executor().advance_clock(Duration::from_millis(650));
    settle(cx, &fx);
    let inner = format!("entry-{}", s(&alpha.join("inner.txt")));
    assert!(rendered(cx, &fx, &inner), "the folder sprang open");
    let inside = centre_of(cx, &fx, inner.clone());
    let inside = gpui_kit::point(inside.x - gpui_kit::px(60.), inside.y);
    pointer(cx, &fx, held(inside));
    pointer(
        cx,
        &fx,
        gpui_kit::MouseUpEvent {
            button: gpui_kit::MouseButton::Left,
            position: inside,
            modifiers: gpui_kit::Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input(),
    );
    wait_for(cx, &fx, "the restore", |_, _| {
        alpha.join("notes.txt").is_file()
    });
    assert!(!notes.exists(), "restored into the peek's folder");
    assert!(!rendered(cx, &fx, &inner), "the drop closed the peek");
}

/// `miller-columns-mutations.spec` "removes a deleted sibling from its
/// Miller source column": a column folder's context menu (`handleContextMenu`,
/// `withExternalEntry`) deletes it to the trash after the confirmation,
/// and it leaves its column without a watcher event.
#[gpui_kit::test]
fn a_miller_column_folder_is_deleted_from_its_context_menu(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let beta = fx.root.join("beta");
    fs::create_dir(&beta).unwrap();
    let alpha = s(&fx.root.join("alpha"));
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |p, cx| p.navigate(&alpha, cx))
    });
    run(cx, &fx, CommandId::MillerLayers1);
    let entry = format!("miller-entry-{}", s(&beta));
    assert!(rendered(cx, &fx, &entry), "the column lists the sibling");
    cx.update_window(fx.handle, |_, w, cx| w.right_click(entry.clone(), cx))
        .unwrap();
    settle(cx, &fx);
    let want = gpui_kit::ElementId::from(gpui_kit::SharedString::from("popup-menu"));
    let row = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| t.path().contains(&want) && t.text() == "Delete")
                .find_map(|t| {
                    t.path().iter().rev().find_map(|id| match id {
                        gpui_kit::ElementId::NamedInteger(name, ix)
                            if name.as_ref() == "menu-row" =>
                        {
                            Some(*ix as usize)
                        }
                        _ => None,
                    })
                })
                .expect("a Delete row")
        })
        .unwrap();
    cx.update_window(fx.handle, |_, w, cx| w.within("popup-menu").click(row, cx))
        .unwrap();
    settle(cx, &fx);
    assert!(has_dialog(cx, &fx), "Delete asks first");
    confirm(cx, &fx);
    let gone = beta.clone();
    wait_for(cx, &fx, "the folder to leave its column", move |cx, fx| {
        !gone.exists() && !rendered(cx, fx, &entry)
    });
    assert!(fx.root.join("alpha").is_dir(), "only the chosen folder");
    open_bin(cx, &fx, 1);
    assert_eq!(names_in_bin(cx, &fx), ["beta"]);
}

fn texts_in(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Vec<String> {
    let want = gpui_kit::ElementId::from(gpui_kit::SharedString::from(id.to_string()));
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

/// KIT-5: a Recycle Bin row's menu is the file menu's drawing with the
/// Trash's own actions (`ContextMenu.svelte` lists the contributed
/// `trash.restore` and `trash.delete`, `state/trash-location.ts`): Restore,
/// then Permanently Delete…, no rule between them, each with its glyph.
/// Restore runs on the selection; Shift+F10 opens the same menu, never the
/// file menu (off the rows: `a_press_off_the_bins_rows_opens_its_background_menu`).
#[gpui_kit::test]
fn a_bin_rows_menu_offers_the_trash_actions_and_restores(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let notes = fx.root.join("notes.txt");
    trash(cx, &fx, &notes);
    open_bin(cx, &fx, 1);
    let entry = bin_entries(cx, &fx).remove(0);
    cx.update_window(fx.handle, |_, w, cx| w.right_click(bin_row(&entry), cx))
        .unwrap();
    settle(cx, &fx);
    assert_eq!(
        texts_in(cx, &fx, "popup-menu"),
        ["Restore", "Permanently Delete\u{2026}"]
    );
    for ix in [0usize, 1] {
        assert!(
            cx.update_window(fx.handle, |_, w, _| {
                w.within("popup-menu").try_find(("menu-icon", ix)).is_some()
            })
            .unwrap(),
            "row {ix} leads with its glyph"
        );
    }
    let menu = cx
        .update_window(fx.handle, |_, w, _| w.find("popup-menu").bounds())
        .unwrap();
    assert!(
        menu.size.width >= gpui_kit::px(220.),
        "the file menu's 220px: {menu:?}"
    );
    // Its rows hold the layout invariants at 100% and 150%.
    for zoom in [100u32, 150] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        settle(cx, &fx);
        cx.update_window(fx.handle, |_, w, cx| w.right_click(bin_row(&entry), cx))
            .unwrap();
        settle(cx, &fx);
        let surface = cx
            .update_window(fx.handle, |_, w, _| {
                use common::layout::{self, Axis, Rect, Role};
                let menu = Rect::of(w.find("popup-menu").bounds());
                let inset = (5. * zoom as f32 / 100.).floor();
                let content = Rect::new(
                    menu.x0 + inset,
                    menu.y0 + inset,
                    menu.x1 - inset,
                    menu.y1 - inset,
                );
                layout::collect(w, "bin menu", &["popup-menu"], content, Axis::Y, |id| {
                    if id.parse::<usize>().is_ok() {
                        Some(Role::Item)
                    } else if id.starts_with("menu-") {
                        Some(Role::Part)
                    } else {
                        None
                    }
                })
            })
            .unwrap();
        assert_eq!(
            surface
                .nodes
                .iter()
                .filter(|n| n.role == common::layout::Role::Item)
                .count(),
            2,
            "both rows observed at {zoom}%"
        );
        common::layout::assert_clean(&surface, &format!("bin menu at {zoom}%"));
    }
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 100.));
    settle(cx, &fx);

    press(cx, &fx, "escape");

    // Shift+F10 on the selection: the bin's menu, not the file menu.
    click(cx, &fx, bin_row(&entry));
    keys(cx, &fx, "shift-f10");
    assert_eq!(
        texts_in(cx, &fx, "popup-menu"),
        ["Restore", "Permanently Delete\u{2026}"]
    );
    cx.update_window(fx.handle, |_, w, cx| {
        w.within("popup-menu").click(0usize, cx)
    })
    .unwrap();
    settle(cx, &fx);
    wait_for(cx, &fx, "the restore", |cx, fx| {
        notes.exists() && bin_entries(cx, fx).is_empty()
    });
    assert!(!rendered(cx, &fx, "popup-menu"), "the choice closed it");
}

/// A right press in the file list near its bottom, below its last row, so
/// off every row however few it lists.
fn right_click_body(cx: &mut TestAppContext, fx: &Fixture) {
    let scope = pane_scope(cx, fx);
    cx.update_window(fx.handle, |_, w, cx| {
        let body = w.find(scope.clone()).bounds();
        let at = gpui_kit::point(body.size.width / 2., body.size.height - px(24.));
        w.click_with_options(
            scope,
            gpui_kit::test::ClickOptions::new()
                .with_offset(at)
                .with_button(gpui_kit::MouseButton::Right),
            cx,
        )
    })
    .unwrap();
    settle(cx, fx);
}

/// The bin's menu surface at `zoom`: its rows (numeric ids) and their
/// parts (`menu-*`) hold the layout invariants inside the card's padding.
fn assert_bin_menu_clean(cx: &mut TestAppContext, fx: &Fixture, zoom: f32, rows: usize) {
    let surface = cx
        .update_window(fx.handle, |_, w, _| {
            use common::layout::{self, Axis, Rect, Role};
            let menu = Rect::of(w.find("popup-menu").bounds());
            let inset = (5. * zoom / 100.).floor();
            let content = Rect::new(
                menu.x0 + inset,
                menu.y0 + inset,
                menu.x1 - inset,
                menu.y1 - inset,
            );
            layout::collect(w, "bin menu", &["popup-menu"], content, Axis::Y, |id| {
                if id.parse::<usize>().is_ok() {
                    Some(Role::Item)
                } else if id.starts_with("menu-") {
                    Some(Role::Part)
                } else {
                    None
                }
            })
        })
        .unwrap();
    assert_eq!(
        surface
            .nodes
            .iter()
            .filter(|n| n.role == common::layout::Role::Item)
            .count(),
        rows,
        "every row observed at {zoom}%"
    );
    common::layout::assert_clean(&surface, &format!("bin menu at {zoom}%"));
}

/// KIT-B-R1, PX6-N9: a right press off the bin's rows clears the selection
/// and opens the Trash's background menu: the View section, then "Open in
/// System File Manager" (`trash.open-system`, `when: entries.length ===
/// 0`) with its glyph; choosing it asks the
/// platform's Recycle Bin launcher once (`openRecycleBin`), and a refusal
/// is the WebView's error toast (`openRecycleBinWithFeedback`).
#[gpui_kit::test]
fn a_press_off_the_bins_rows_opens_its_background_menu(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let asked = Rc::new(std::cell::Cell::new(0usize));
    let count = asked.clone();
    cx.update(|cx| {
        cx.global_mut::<AppState>().recycle_bin = Rc::new(move || {
            count.set(count.get() + 1);
            Box::pin(async { Ok(()) })
        })
    });
    trash(cx, &fx, &fx.root.join("notes.txt"));
    open_bin(cx, &fx, 1);
    let entry = bin_entries(cx, &fx).remove(0);
    click(cx, &fx, bin_row(&entry));
    for zoom in [100f32, 150.] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        settle(cx, &fx);
        right_click_body(cx, &fx);
        settle(cx, &fx);
        assert_eq!(
            texts_in(cx, &fx, "popup-menu"),
            BIN_BACKGROUND,
            "{zoom}%: the Trash's background menu"
        );
        let open = menu_row(cx, &fx, "Open in System File Manager");
        assert!(
            cx.update_window(fx.handle, |_, w, _| {
                w.within("popup-menu")
                    .try_find(("menu-icon", open))
                    .is_some()
            })
            .unwrap(),
            "it leads with its glyph"
        );
        assert_eq!(
            selected_count(cx, &fx),
            0,
            "the press cleared the selection"
        );
        assert_bin_menu_clean(cx, &fx, zoom, 7);
        press(cx, &fx, "escape");
    }
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 100.));
    settle(cx, &fx);
    right_click_body(cx, &fx);
    settle(cx, &fx);
    choose(cx, &fx, "Open in System File Manager");
    assert_eq!(asked.get(), 1, "the launcher was asked once");
    assert!(!rendered(cx, &fx, "popup-menu"), "the choice closed it");
    assert!(
        !ws_toasts(cx, &fx)
            .iter()
            .any(|(_, m)| m.contains("Could not open Recycle Bin")),
        "no error on success: {:?}",
        ws_toasts(cx, &fx)
    );
    assert_eq!(bin_entries(cx, &fx).len(), 1, "the bin is unchanged");

    // A launcher that fails: the WebView's error toast.
    cx.update(|cx| {
        cx.global_mut::<AppState>().recycle_bin =
            Rc::new(|| Box::pin(async { Err("no file manager".to_string()) }))
    });
    right_click_body(cx, &fx);
    settle(cx, &fx);
    choose(cx, &fx, "Open in System File Manager");
    assert!(
        ws_toasts(cx, &fx)
            .iter()
            .any(|(k, m)| *k == ToastKind::Error
                && m == "Could not open Recycle Bin: no file manager"),
        "{:?}",
        ws_toasts(cx, &fx)
    );
}

/// KIT-B-R3: Shift+F10 in the bin opens its menu where WebKit opens the
/// keyboard menu for the focused row (`EventHandler::
/// sendContextMenuEventForKey`: the row's left edge, 1px above its
/// bottom), at 100% and 150%, and wherever the cursor row is (the second
/// row after Down); never at the file list's last-known row.
#[gpui_kit::test]
fn shift_f10_in_the_bin_opens_at_the_cursor_row(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // A file row painted first, so a stale anchor would be the list's.
    select_file(cx, &fx, &fx.root.join("zeta.md"));
    trash(cx, &fx, &fx.root.join("notes.txt"));
    trash(cx, &fx, &fx.root.join("zeta.md"));
    open_bin(cx, &fx, 2);
    for zoom in [100f32, 150.] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        settle(cx, &fx);
        let entries = bin_entries(cx, &fx);
        click(cx, &fx, bin_row(&entries[0]));
        for (step, want) in [(None, &entries[0]), (Some("down"), &entries[1])] {
            if let Some(key) = step {
                keys(cx, &fx, key);
            }
            keys(cx, &fx, "shift-f10");
            let want_row = bin_row(want);
            let (row, menu) = cx
                .update_window(fx.handle, |_, w, _| {
                    (
                        w.find(want_row.clone()).bounds(),
                        w.find("popup-menu").bounds(),
                    )
                })
                .unwrap();
            assert_eq!(
                texts_in(cx, &fx, "popup-menu"),
                ["Restore", "Permanently Delete\u{2026}"]
            );
            let at = gpui_kit::point(row.left(), row.bottom() - px(1.));
            assert!(
                (menu.origin.x - at.x).abs() <= px(1.) && (menu.origin.y - at.y).abs() <= px(1.),
                "{zoom}%: the menu's corner {:?} is the row's anchor {at:?} ({row:?})",
                menu.origin
            );
            assert_bin_menu_clean(cx, &fx, zoom, 2);
            press(cx, &fx, "escape");
        }
    }
}

/// KIT-B-R11 review: a right press off the bin's rows clears the selection
/// and puts the keyboard on the list, not on a row (the WebView's
/// `.file-list` takes the press's focus; `clearSelection` keeps the
/// cursor), as in any folder: the bin is the file list.
/// Shift+F10 then opens the background menu at WebKit's keyboard anchor for
/// the list (its box's left edge, 1px above its bottom), not under the
/// cursor row; an arrow key puts the keyboard back on a row.
#[gpui_kit::test]
fn shift_f10_after_a_press_off_the_rows_opens_the_background_menu_at_the_list(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    trash(cx, &fx, &fx.root.join("notes.txt"));
    trash(cx, &fx, &fx.root.join("zeta.md"));
    open_bin(cx, &fx, 2);
    let entries = bin_entries(cx, &fx);
    click(cx, &fx, bin_row(&entries[0]));
    let scope = pane_scope(cx, &fx);
    let body = cx
        .update_window(fx.handle, |_, w, _| w.find(scope.clone()).bounds())
        .unwrap();
    let anchor = gpui_kit::point(body.left(), body.bottom() - px(1.));
    let menu = |cx: &mut TestAppContext| {
        cx.update_window(fx.handle, |_, w, _| w.find("popup-menu").bounds())
            .unwrap()
    };
    right_click_body(cx, &fx);
    assert_eq!(texts_in(cx, &fx, "popup-menu"), BIN_BACKGROUND);
    press(cx, &fx, "escape");
    keys(cx, &fx, "shift-f10");
    assert_eq!(
        texts_in(cx, &fx, "popup-menu"),
        BIN_BACKGROUND,
        "the background menu: nothing is selected"
    );
    // At the anchor, kept 12px inside the window as a menu opened there
    // by the pointer is (`fixedMenuPosition(..., 12)`).
    let keyed = menu(cx);
    let window = cx
        .update_window(fx.handle, |_, w, _| w.viewport_size())
        .unwrap();
    let want = gpui_kit::point(
        anchor
            .x
            .min(window.width - keyed.size.width - px(12.))
            .max(px(12.)),
        anchor
            .y
            .min(window.height - keyed.size.height - px(12.))
            .max(px(12.)),
    );
    assert!(
        (keyed.origin.x - want.x).abs() <= px(1.) && (keyed.origin.y - want.y).abs() <= px(1.),
        "at the list's keyboard anchor {anchor:?} ({want:?}), not the cursor row: {keyed:?}"
    );
    press(cx, &fx, "escape");
    // An arrow key: the keyboard is on a row again.
    keys(cx, &fx, "down");
    keys(cx, &fx, "shift-f10");
    let row = cx
        .update_window(fx.handle, |_, w, _| w.find(bin_row(&entries[1])).bounds())
        .unwrap();
    let keyed = menu(cx);
    assert!(
        (keyed.origin.x - row.left()).abs() <= px(1.)
            && (keyed.origin.y - (row.bottom() - px(1.))).abs() <= px(1.),
        "under the cursor row {row:?}: {keyed:?}"
    );
    press(cx, &fx, "escape");
}

/// USER-3b: a bin row drags with the ghost the WebView's `FileItem` row
/// makes: the row's icon box over its name, not the name alone; a
/// multi-drag fans the stack with a count.
#[gpui_kit::test]
fn a_bin_row_drags_with_its_icon_over_its_name(cx: &mut TestAppContext) {
    use gpui_kit::{
        point, px, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    };
    let fx = fixture(cx);
    trash(cx, &fx, &fx.root.join("zeta.md"));
    open_bin(cx, &fx, 1);
    let entry = bin_entries(cx, &fx).remove(0);
    let row = cx
        .update_window(fx.handle, |_, w, _| w.find(bin_row(&entry)).bounds())
        .unwrap();
    let from = point(row.left() + px(120.), row.center().y);
    let to = from + point(px(40.), px(30.));
    let send = |cx: &mut TestAppContext, e: gpui_kit::PlatformInput| {
        cx.update_window(fx.handle, |_, w, cx| {
            w.dispatch_event(e, cx);
        })
        .unwrap();
    };
    let moved = |at, held: bool| {
        MouseMoveEvent {
            position: at,
            pressed_button: held.then_some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }
        .to_platform_input()
    };
    send(cx, moved(from, false));
    send(
        cx,
        MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    for step in 1..=3 {
        let f = step as f32 / 3.;
        send(
            cx,
            moved(
                point(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f),
                true,
            ),
        );
    }
    settle(cx, &fx);
    let find = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(fx.handle, move |_, w, _| w.try_find(id).map(|e| e.bounds()))
            .unwrap()
    };
    let picture = find(cx, "drag-ghost-picture").expect("the ghost carries the row's icon");
    let label = find(cx, "drag-ghost-label").expect("and its name");
    assert!(
        (f32::from(picture.size.width) - 22.).abs() < 0.6,
        "the Details icon box: {picture:?}"
    );
    assert!(
        label.top() >= picture.bottom(),
        "the name sits below the icon"
    );
    let drawn = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| {
                    t.path()
                        .contains(&gpui_kit::ElementId::from("drag-ghost-label"))
                })
                .map(|t| t.text().to_string())
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(drawn, ["zeta.md"]);
    cx.update_window(fx.handle, |_, w, cx| cx.stop_active_drag(w))
        .unwrap();
}

/// Batch BIN review: what the pane lists decides bin-ness, not where its
/// history points. Leaving the bin for a folder not yet listed keeps the
/// bin's rows drawn until the folder lands; meanwhile they stay bin rows:
/// the bin's headers, a drag that restores by ID (`TrashDrag`, never a
/// transfer of `trash://` paths).
#[gpui_kit::test]
fn bin_rows_stay_bin_rows_until_the_next_folder_lands(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    trash(cx, &fx, &fx.root.join("notes.txt"));
    open_bin(cx, &fx, 1);
    let entry = bin_entries(cx, &fx).remove(0);
    let alpha = s(&fx.root.join("alpha"));
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |p, cx| p.navigate(&alpha, cx))
    });
    assert!(
        rendered(cx, &fx, &bin_row(&entry)),
        "the bin's row is drawn until alpha lands"
    );
    let painted: Vec<String> = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .map(|t| t.text().to_string())
                .collect()
        })
        .unwrap();
    assert!(
        painted.iter().any(|t| t == "DATE DELETED"),
        "the bin's headers over its rows: {painted:?}"
    );
    let in_bin = fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).in_bin());
    assert!(in_bin, "the listed bin is the bin");
    settle(cx, &fx);
    let in_bin = fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).in_bin());
    assert!(!in_bin, "alpha landed");
    assert!(rendered(
        cx,
        &fx,
        &format!("entry-{}", s(&fx.root.join("alpha/inner.txt")))
    ));
}

/// Batch BIN review: the bin is no folder. A file row dragged from the
/// other pane and dropped on the bin's background is refused: nothing
/// moves, no transfer targets `trash://` (the session refused it with an
/// "Invalid path" error toast).
#[gpui_kit::test]
fn a_drop_on_the_bins_background_moves_nothing(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-d");
    run(cx, &fx, CommandId::OpenRecycleBin);
    wait_for(cx, &fx, "the empty bin", |cx, fx| {
        fx.ws
            .read_with(cx, |ws, cx| ws.active_pane().read(cx).in_bin())
    });
    let scope = pane_scope(cx, &fx);
    let zeta = fx.root.join("zeta.md");
    let (from, to) = cx
        .update_window(fx.handle, |_, w, _| {
            let row = w.find(format!("entry-{}", s(&zeta))).bounds();
            let body = w.find(scope.clone()).bounds();
            (
                gpui_kit::point(row.origin.x + px(40.), row.center().y),
                gpui_kit::point(body.center().x, body.bottom() - px(40.)),
            )
        })
        .unwrap();
    cx.update_window(fx.handle, |_, w, cx| w.drag(from, to, cx))
        .unwrap();
    settle(cx, &fx);
    assert!(zeta.exists(), "the file stays where it was");
    assert!(
        ws_toasts(cx, &fx).is_empty(),
        "refused quietly, as a drop the bin does not take: {:?}",
        ws_toasts(cx, &fx)
    );
    assert!(
        !Path::new("trash:").exists(),
        "nothing lands in a relative trash: folder"
    );
}

/// Batch BIN review: every suite's `AppState` lists only the sandbox's
/// private trash (`common::sandbox`), never another mount's trash, where
/// the user's own items live (`/tmp/.Trash-$UID` on this kind of host).
#[test]
fn the_sandbox_lists_only_its_private_trash() {
    let _serial = take_the_trash();
    let listing =
        futures::executor::block_on(explorer_gpui::ui::file_actions::default_trash_lister()())
            .expect("the private trash lists");
    assert_eq!(
        listing
            .entries
            .iter()
            .map(|e| e.original_path.clone())
            .collect::<Vec<_>>(),
        Vec::<Option<String>>::new(),
        "an emptied private trash lists nothing"
    );
}

/// `trash-view` (#1554): Enter on a trashed folder is no open. The bin is
/// not a folder to enter, so the pane stays in `trash://`, the folder's
/// payload stays in the trash, and a toast says how to get it back.
#[gpui_kit::test]
fn enter_on_a_trashed_folder_explains_restore_and_stays_in_the_bin(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    trash(cx, &fx, &alpha);
    open_bin(cx, &fx, 1);
    let entry = bin_entries(cx, &fx).remove(0);
    assert_eq!(entry.name, "alpha");
    click(cx, &fx, bin_row(&entry));
    press(cx, &fx, "enter");
    let want = "Restore alpha to open it. Right-click it and choose Restore.";
    assert!(
        ws_toasts(cx, &fx)
            .iter()
            .any(|(k, m)| *k == ToastKind::Info && m == want),
        "{:?}",
        ws_toasts(cx, &fx)
    );
    let in_bin = fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).in_bin());
    assert!(in_bin, "Enter did not leave the bin");
    assert_eq!(names_in_bin(cx, &fx), vec!["alpha".to_string()]);
    assert!(!alpha.exists(), "nothing was restored by opening");
    assert!(
        rendered(cx, &fx, &bin_row(&entry)),
        "the row is still listed"
    );
}

/// The id of the sidebar's Bookmarks row labelled `label`.
fn bookmark_row(cx: &mut TestAppContext, fx: &Fixture, label: &str) -> String {
    (0..12)
        .map(|i| format!("side-Bookmarks-{i}"))
        .find(|id| {
            let id = gpui_kit::ElementId::from(gpui_kit::SharedString::from(id.clone()));
            cx.update_window(fx.handle, |_, w, _| {
                gpui_kit::base::test_support::texts(w)
                    .into_iter()
                    .any(|t| t.path().contains(&id) && t.text() == label)
            })
            .unwrap()
        })
        .unwrap_or_else(|| panic!("a {label} bookmark row"))
}

/// `trash-drag-restore` (#1554) onto the sidebar: a bin row dropped on a
/// bookmark row restores into that bookmark's folder, for a file and for a
/// folder alike. A trashed folder is not pinned the way a live one is.
#[gpui_kit::test]
fn bin_rows_dropped_on_a_bookmark_restore_into_it_and_pin_nothing(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let dest = fx.root.join("dest");
    fs::create_dir(&dest).unwrap();
    let dest_wire = s(&dest);
    cx.update(|cx| {
        AppState::update_store(cx, |st| {
            st.add_bookmark(&dest_wire);
        });
    });
    settle(cx, &fx);
    let bookmarks_before = cx.update(|cx| AppState::get(cx).store.bookmarks.clone());
    trash(cx, &fx, &fx.root.join("notes.txt"));
    trash(cx, &fx, &fx.root.join("alpha"));
    open_bin(cx, &fx, 2);
    let entries = bin_entries(cx, &fx);
    let by_name = |n: &str| entries.iter().find(|e| e.name == n).unwrap().clone();
    let row = bookmark_row(cx, &fx, "dest");

    drag_row(cx, &fx, bin_row(&by_name("notes.txt")), row.clone());
    wait_for(cx, &fx, "the file to be restored", |_, _| {
        dest.join("notes.txt").is_file()
    });
    assert!(
        !fx.root.join("notes.txt").exists(),
        "restored into the bookmark, not its origin"
    );

    drag_row(cx, &fx, bin_row(&by_name("alpha")), row);
    wait_for(cx, &fx, "the folder to be restored", |_, _| {
        dest.join("alpha/inner.txt").is_file()
    });
    assert!(!fx.root.join("alpha").exists());
    wait_for(cx, &fx, "the bin to empty", |cx, fx| {
        bin_entries(cx, fx).is_empty()
    });
    assert_eq!(
        cx.update(|cx| AppState::get(cx).store.bookmarks.clone()),
        bookmarks_before,
        "a restore pins nothing"
    );
}

/// How many items the private trash holds on disk.
fn trashed_on_disk() -> usize {
    fs::read_dir(home_trash().join("files")).map_or(0, |d| d.count())
}

/// #2234: right-clicking the sidebar's Recycle Bin offers "Empty Recycle
/// Bin\u{2026}", which asks before permanently deleting everything in the
/// Trash (Cancel leaves it), and says so when the Trash is already empty.
/// It works from any folder, not only from the bin.
#[gpui_kit::test]
fn the_sidebars_recycle_bin_menu_empties_the_trash_after_confirmation(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let bin = bookmark_row(cx, &fx, "Recycle Bin");
    // Already empty: a notice, no dialog.
    cx.update_window(fx.handle, |_, w, cx| w.right_click(bin.clone(), cx))
        .unwrap();
    settle(cx, &fx);
    assert_eq!(
        texts_in(cx, &fx, "popup-menu"),
        ["Empty Recycle Bin\u{2026}"]
    );
    choose(cx, &fx, "Empty Recycle Bin\u{2026}");
    wait_for(cx, &fx, "the notice", |cx, fx| {
        ws_toasts(cx, fx)
            .iter()
            .any(|(k, m)| *k == ToastKind::Info && m == "The Trash is already empty")
    });
    assert!(!has_dialog(cx, &fx), "nothing to delete asks nothing");

    trash(cx, &fx, &fx.root.join("notes.txt"));
    trash(cx, &fx, &fx.root.join("zeta.md"));
    assert_eq!(trashed_on_disk(), 2);
    cx.update_window(fx.handle, |_, w, cx| w.right_click(bin.clone(), cx))
        .unwrap();
    settle(cx, &fx);
    choose(cx, &fx, "Empty Recycle Bin\u{2026}");
    wait_for(cx, &fx, "the dialog", has_dialog);
    press(cx, &fx, "escape");
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx, &fx);
    assert_eq!(trashed_on_disk(), 2, "Cancel leaves the Trash alone");

    cx.update_window(fx.handle, |_, w, cx| w.right_click(bin, cx))
        .unwrap();
    settle(cx, &fx);
    choose(cx, &fx, "Empty Recycle Bin\u{2026}");
    wait_for(cx, &fx, "the dialog", has_dialog);
    confirm(cx, &fx);
    wait_for(cx, &fx, "the Trash to empty", |_, _| trashed_on_disk() == 0);
}

/// `trash-drop.ts` (#2290): the terminal takes no trash item, as it has no
/// path to type, and neither does the sidebar beside its folders. Both say
/// why, and the item stays in the bin.
#[gpui_kit::test]
fn a_refused_drag_out_of_the_bin_says_why(cx: &mut TestAppContext) {
    use explorer_gpui::domain::trash_label::{
        platform_trash_text, TRASH_HAS_NO_PATH, TRASH_NEEDS_FOLDER,
    };
    let fx = fixture(cx);
    trash(cx, &fx, &fx.root.join("notes.txt"));
    open_bin(cx, &fx, 1);
    let row = bin_row(&bin_entries(cx, &fx)[0]);
    let said = |cx: &mut TestAppContext, text: &str| {
        let want = (ToastKind::Info, platform_trash_text(text));
        let toasts = ws_toasts(cx, &fx);
        assert!(toasts.contains(&want), "{want:?} in {toasts:?}");
    };

    // The section's header is its other space.
    drag_row(cx, &fx, row.clone(), "side-header-Bookmarks".into());
    said(cx, TRASH_NEEDS_FOLDER);

    // The pane must stay in the bin when the shell reports its folder.
    cx.update(|cx| AppState::update_settings(cx, |s| s.explorer_follows_terminal = false));
    run(cx, &fx, CommandId::OpenTerminal);
    assert!(rendered(cx, &fx, "terminal-panel"));
    drag_row(cx, &fx, row, "terminal-panel".into());
    said(cx, TRASH_HAS_NO_PATH);
    assert_eq!(names_in_bin(cx, &fx), ["notes.txt"]);
}

/// #2284: F5 reports its result in the bin as in a folder.
#[gpui_kit::test]
fn a_refresh_of_the_bin_says_whether_anything_changed(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    trash(cx, &fx, &fx.root.join("notes.txt"));
    open_bin(cx, &fx, 1);
    press(cx, &fx, "f5");
    let toasts = ws_toasts(cx, &fx);
    let want = (ToastKind::Info, "Already up to date".to_string());
    assert!(toasts.contains(&want), "{toasts:?}");
}

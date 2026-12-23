//! Dragging entries out of the window into other apps (AUD-5, `58b108705`,
//! `R:tauri-16`, `LB:file-drag-carrier`): an entry drag that leaves its
//! window becomes an OS file drag carrying the dragged paths as
//! `text/uri-list`, with the ghost as its drag image (USER-3b). A cancelled
//! OS drag leaves no drag of ours behind, an OS drag that comes back drops
//! through the in-app path, and a drop inside the window never involves the
//! OS. The test platform records what the window offered the OS
//! (`TestAppContext::external_drags`); `gpui-pre-linux` serves it on Wayland.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::app_state::{AppState, BlockingPool};
use explorer_gpui::ui::pane::ToastKind;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, ExternalDragPayload,
    ExternalPaths, FileDragPaths, FileDropEvent, Modifiers, MouseButton, Pixels, PlatformInput,
    Point, TestAppContext, WindowBounds, WindowOptions,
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

/// root/{alpha/, beta/, notes.txt, zeta.md} in a 1000x700 window.
fn fixture(cx: &mut TestAppContext) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("alpha")).unwrap();
    fs::create_dir(root.join("beta")).unwrap();
    fs::write(root.join("notes.txt"), "notes").unwrap();
    fs::write(root.join("zeta.md"), "# zeta").unwrap();
    let start = s(&root);
    cx.executor().allow_parking();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(100.), px(50.)),
                size: size(px(1000.), px(700.)),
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
    settle(cx, fx.handle);
    fx
}

fn settle(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    common::settle(cx, handle, 3);
}

fn entry_id(p: &Path) -> String {
    format!("entry-{}", s(p))
}

fn centre(cx: &mut TestAppContext, handle: AnyWindowHandle, id: String) -> Point<Pixels> {
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.find(id).bounds().center()
    })
    .unwrap()
}

fn toasts(cx: &mut TestAppContext, ws: &Entity<WorkspaceView>) -> Vec<(ToastKind, String)> {
    ws.read_with(cx, |ws, _| ws.toasts())
}

fn send(cx: &mut TestAppContext, handle: AnyWindowHandle, event: PlatformInput) {
    cx.update_window(handle, |_, w, cx| {
        w.dispatch_event(event, cx);
    })
    .unwrap();
}

/// Presses on `source`'s row, starts a drag and moves it, button held, out
/// past the window's left edge.
fn drag_out(cx: &mut TestAppContext, fx: &Fixture, source: &Path) {
    let start = centre(cx, fx.handle, entry_id(source));
    cx.update_window(fx.handle, |_, w, cx| {
        w.pointer_move(start, None, cx);
        w.pointer_down(start, MouseButton::Left, cx);
        w.pointer_move(
            point(start.x + px(20.), start.y),
            Some(MouseButton::Left),
            cx,
        );
        w.pointer_move(point(px(-40.), start.y), Some(MouseButton::Left), cx);
        w.render_frame(cx);
    })
    .unwrap();
}

fn ghost_drawn(cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.try_find("drag-ghost").is_some()
    })
    .unwrap()
}

fn has_drag(cx: &mut TestAppContext) -> bool {
    cx.update(|cx| cx.has_active_drag())
}

fn offered(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Vec<FileDragPaths> {
    cx.update(|_| ());
    cx.external_drags(handle)
        .into_iter()
        .filter_map(|payload| match payload {
            ExternalDragPayload::Files(files) => Some(files),
            ExternalDragPayload::InApp(_) => None,
        })
        .collect()
}

/// A two-entry selection (a file and a folder) dragged out of the window is
/// handed to the OS: both paths, each with whether it is a folder, and the
/// ghost as its image with the pointer on its (30, 30). The window no
/// longer draws the ghost: the OS owns the drag.
#[gpui_kit::test]
fn a_drag_leaving_the_window_hands_its_paths_and_ghost_to_the_os(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.set_start_external_drag_result(fx.handle, true);
    let (notes, alpha) = (fx.root.join("notes.txt"), fx.root.join("alpha"));
    cx.update_window(fx.handle, |_, w, cx| {
        w.click(entry_id(&notes), cx);
        w.click_with_modifiers(
            entry_id(&alpha),
            Modifiers {
                control: true,
                ..Default::default()
            },
            cx,
        );
    })
    .unwrap();
    settle(cx, fx.handle);
    drag_out(cx, &fx, &notes);

    let drags = offered(cx, fx.handle);
    assert_eq!(drags.len(), 1, "one OS drag, started once");
    let mut entries = drags[0].entries().to_vec();
    entries.sort();
    assert_eq!(entries, [(alpha.clone(), true), (notes.clone(), false)]);
    let image = drags[0].image().expect("the ghost as the drag image");
    assert!(image.is_valid(), "{image:?}");
    let drawn = image
        .bgra
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[3] > 0)
        .count();
    assert!(drawn > 100, "the ghost is drawn on it: {drawn} pixels");
    let (hx, hy) = (image.hotspot.x.0, image.hotspot.y.0);
    assert!(
        hx > 0 && hy > 0 && hx < image.size.width.0 && hy < image.size.height.0,
        "the pointer is on the image: {image:?}"
    );

    assert!(!has_drag(cx), "the OS owns the drag");
    assert!(!ghost_drawn(cx, fx.handle), "no ghost left in the window");
    assert!(notes.is_file() && alpha.is_dir(), "nothing moved");
}

/// A single entry's image is its ghost with the pointer exactly on the
/// ghost's (30, 30) at the window's scale: nothing of it overhangs.
#[gpui_kit::test]
fn a_single_entry_drag_image_holds_the_pointer_on_the_ghosts_hotspot(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.set_start_external_drag_result(fx.handle, true);
    let zeta = fx.root.join("zeta.md");
    drag_out(cx, &fx, &zeta);
    let drags = offered(cx, fx.handle);
    assert_eq!(drags[0].entries(), [(zeta, false)]);
    let image = drags[0].image().expect("an image");
    let scale = cx
        .update_window(fx.handle, |_, w, _| w.scale_factor())
        .unwrap();
    let at = (30.0 * scale).round() as i32;
    assert_eq!((image.hotspot.x.0, image.hotspot.y.0), (at, at));
    // The ghost is at most 120px wide.
    assert!(
        image.size.width.0 as f32 <= (120.0 * scale).ceil(),
        "{image:?}"
    );
}

/// The OS drag ended without a drop of ours (cancelled, refused, or taken
/// by another app): nothing of the drag is left. The window draws no
/// ghost, and a later OS drop of the same file into another of this app's
/// windows is another app's copy, not ours: the window it came from hears
/// nothing of it and has nothing to undo.
#[gpui_kit::test]
fn an_ended_os_drag_leaves_no_drag_of_ours_behind(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.set_start_external_drag_result(fx.handle, true);
    let zeta = fx.root.join("zeta.md");
    drag_out(cx, &fx, &zeta);
    send(cx, fx.handle, PlatformInput::FileDrop(FileDropEvent::Ended));
    settle(cx, fx.handle);
    assert!(!has_drag(cx));
    assert!(!ghost_drawn(cx, fx.handle));

    cx.simulate_keystrokes(fx.handle, "ctrl-n");
    settle(cx, fx.handle);
    let child = cx
        .windows()
        .into_iter()
        .find(|h| *h != fx.handle)
        .expect("a second window");
    settle(cx, child);
    let child_ws = cx.update(|cx| ui::workspace_of(child, cx)).unwrap();
    let beta = s(&fx.root.join("beta"));
    child_ws.update(cx, |ws, cx| ws.navigate_active(&beta, cx));
    settle(cx, child);
    // The button is still held from another app's drag: no pointer moves
    // over our windows end anything first.
    let target = centre(cx, child, "pane-1".into());
    let mut vcx = gpui_kit::VisualTestContext::from_window(child, cx);
    vcx.simulate_event(FileDropEvent::Entered {
        position: target,
        paths: ExternalPaths(vec![zeta.clone()].into()),
    });
    vcx.simulate_event(FileDropEvent::Submit { position: target });
    settle(cx, child);
    settle(cx, fx.handle);
    assert!(fx.root.join("beta/zeta.md").is_file(), "copied");
    assert!(zeta.is_file(), "the original stays");
    assert!(
        !toasts(cx, &fx.ws)
            .iter()
            .any(|(_, text)| text.contains("beta")),
        "the window the drag left hears nothing of another app's drop: {:?}",
        toasts(cx, &fx.ws)
    );
}

/// An OS drag that comes back into its own window drops as the in-app
/// drag it was: onto a folder row it moves there, as an in-window drop
/// does (the WebView's native drag drops in-app the same way).
#[gpui_kit::test]
fn an_os_drag_back_in_its_window_drops_through_the_in_app_path(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.set_start_external_drag_result(fx.handle, true);
    let notes = fx.root.join("notes.txt");
    drag_out(cx, &fx, &notes);
    assert!(!has_drag(cx), "handed to the OS");

    let alpha = centre(cx, fx.handle, entry_id(&fx.root.join("alpha")));
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_event(FileDropEvent::Entered {
        position: alpha,
        paths: ExternalPaths(vec![notes.clone()].into()),
    });
    vcx.simulate_event(FileDropEvent::Pending { position: alpha });
    assert!(has_drag(cx), "the window's own drag again");
    assert!(
        !ghost_drawn(cx, fx.handle),
        "the OS draws the drag image; the window adds no second ghost"
    );
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_event(FileDropEvent::Submit { position: alpha });
    settle(cx, fx.handle);
    assert!(fx.root.join("alpha/notes.txt").is_file(), "moved in");
    assert!(!notes.exists(), "moved, not copied");
    assert!(
        toasts(cx, &fx.ws).contains(&(ToastKind::Info, "Moved 1 item to alpha".into())),
        "{:?}",
        toasts(cx, &fx.ws)
    );
    assert_eq!(offered(cx, fx.handle).len(), 1, "no second OS drag");
    assert!(!has_drag(cx));
}

/// A platform that does not show our drag image (macOS draws its system
/// icons; or no image could be drawn) is offered none, and an OS drag back
/// over the window keeps the window's own ghost, so the pointer is never
/// left without one.
#[gpui_kit::test]
fn without_an_os_image_the_window_keeps_its_ghost_on_return(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.set_start_external_drag_result(fx.handle, true);
    cx.set_shows_external_drag_image(fx.handle, false);
    let notes = fx.root.join("notes.txt");
    drag_out(cx, &fx, &notes);
    let drags = offered(cx, fx.handle);
    assert_eq!(drags.len(), 1);
    assert!(drags[0].image().is_none(), "no image drawn for nothing");
    assert!(!has_drag(cx), "handed to the OS");
    let alpha = centre(cx, fx.handle, entry_id(&fx.root.join("alpha")));
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_event(FileDropEvent::Entered {
        position: alpha,
        paths: ExternalPaths(vec![notes.clone()].into()),
    });
    vcx.simulate_event(FileDropEvent::Pending { position: alpha });
    assert!(has_drag(cx));
    assert!(ghost_drawn(cx, fx.handle), "the window's ghost shows");
}

/// A Miller column's folder entry leaves the window the same way: its
/// folder goes to the OS, with its ghost.
#[gpui_kit::test]
fn a_miller_entry_dragged_out_hands_its_folder_to_the_os(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.set_start_external_drag_result(fx.handle, true);
    let alpha = fx.root.join("alpha");
    cx.update_window(fx.handle, |_, w, cx| w.double_click(entry_id(&alpha), cx))
        .unwrap();
    settle(cx, fx.handle);
    cx.dispatch_action(
        fx.handle,
        explorer_gpui::ui::actions::Run::keys(
            explorer_gpui::domain::commands::CommandId::MillerLayers2,
        ),
    );
    settle(cx, fx.handle);
    let start = centre(cx, fx.handle, format!("miller-entry-{}", s(&alpha)));
    cx.update_window(fx.handle, |_, w, cx| {
        w.pointer_move(start, None, cx);
        w.pointer_down(start, MouseButton::Left, cx);
        w.pointer_move(
            point(start.x + px(20.), start.y),
            Some(MouseButton::Left),
            cx,
        );
        w.pointer_move(point(px(-40.), start.y), Some(MouseButton::Left), cx);
    })
    .unwrap();
    let drags = offered(cx, fx.handle);
    assert_eq!(drags.len(), 1);
    assert_eq!(drags[0].entries(), [(alpha, true)]);
    assert!(drags[0].image().is_some_and(|i| i.is_valid()));
    assert!(!has_drag(cx));
}

/// A drop inside the window never leaves it: the OS is never offered the
/// drag, and the entry moves.
#[gpui_kit::test]
fn an_in_window_drop_never_starts_an_os_drag(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.set_start_external_drag_result(fx.handle, true);
    let notes = fx.root.join("notes.txt");
    let from = centre(cx, fx.handle, entry_id(&notes));
    let to = centre(cx, fx.handle, entry_id(&fx.root.join("alpha")));
    common::drag(cx, fx.handle, from, to);
    settle(cx, fx.handle);
    assert!(fx.root.join("alpha/notes.txt").is_file());
    assert!(offered(cx, fx.handle).is_empty());
}

/// The platform refused the OS drag (X11 and Windows cannot start one yet;
/// AUD-5b): the drag stays the window's, and a release outside it drops
/// nothing and leaves no drag behind.
#[gpui_kit::test]
fn a_refused_os_drag_stays_in_the_window_and_ends_clean(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let notes = fx.root.join("notes.txt");
    drag_out(cx, &fx, &notes);
    assert_eq!(offered(cx, fx.handle).len(), 1, "offered once");
    assert!(has_drag(cx), "still the window's drag");
    cx.update_window(fx.handle, |_, w, cx| {
        w.pointer_up(point(px(-40.), px(200.)), MouseButton::Left, cx)
    })
    .unwrap();
    settle(cx, fx.handle);
    assert!(!has_drag(cx));
    assert!(!ghost_drawn(cx, fx.handle));
    assert!(notes.is_file(), "nothing moved");
}

// The `/tmp/...` paths below are absolute on Unix only.
#[cfg(unix)]
fn uri_list(paths: &[&str]) -> String {
    FileDragPaths::new(paths.iter().map(|p| (PathBuf::from(p), false))).uri_list()
}

/// `text/uri-list` (RFC 2483) as the WebView's drag-out writes it
/// (`703ec8222`, `glib::filename_to_uri`): every line ends in CRLF, and
/// spaces, `#`, `%`, `?`, newlines and non-ASCII names are percent-encoded
/// (as UTF-8 bytes), so one odd name cannot break the receiver's parse of
/// the whole list.
#[cfg(unix)]
#[test]
fn the_uri_list_encodes_every_name_a_receiver_could_misread() {
    assert_eq!(
        uri_list(&["/tmp/a b.txt", "/tmp/été/日本", "/tmp/line\nbreak"]),
        "file:///tmp/a%20b.txt\r\n\
         file:///tmp/%C3%A9t%C3%A9/%E6%97%A5%E6%9C%AC\r\n\
         file:///tmp/line%0Abreak\r\n"
    );
    assert_eq!(
        uri_list(&["/tmp/50%#1?.txt"]),
        "file:///tmp/50%25%231%3F.txt\r\n"
    );
    // RFC 3986 path characters stay as they are, but `;`, as GLib has it.
    assert_eq!(
        uri_list(&["/tmp/it's (1)&+,;=:@~_-.txt"]),
        "file:///tmp/it's%20(1)&+,%3B=:@~_-.txt\r\n"
    );
    // A line break only ever ends a line.
    let list = uri_list(&["/tmp/a\r\nb", "/tmp/c"]);
    assert_eq!(list.matches("\r\n").count(), 2, "{list:?}");
    assert!(!list.replace("\r\n", "").contains(['\r', '\n']));
}

/// A name that is not UTF-8 keeps its bytes; a relative path has no URI
/// and is left out; no paths make an empty list.
#[cfg(unix)]
#[test]
fn the_uri_list_keeps_raw_bytes_and_skips_relative_paths() {
    use std::os::unix::ffi::OsStrExt as _;
    let raw = PathBuf::from(std::ffi::OsStr::from_bytes(b"/tmp/\xff\xfe"));
    let list = FileDragPaths::new([
        (raw, false),
        (PathBuf::from("relative/x"), false),
        (PathBuf::from("/tmp/dir"), true),
    ])
    .uri_list();
    assert_eq!(list, "file:///tmp/%FF%FE\r\nfile:///tmp/dir\r\n");
    assert_eq!(FileDragPaths::default().uri_list(), "");
}

/// Byte for byte `g_filename_to_uri`, the encoder the WebView's drag-out
/// used (reference output from `GLib.filename_to_uri`, GLib 2.8x; the
/// AUD-5 review).
#[cfg(unix)]
#[test]
fn the_uri_list_is_byte_for_byte_g_filename_to_uri() {
    use std::os::unix::ffi::OsStrExt as _;
    let raw = b"/tmp/a;b#c%d?e f+g=h&i,j'k(l)m*n!o$p~q@r:s[t]u{v}w|x^y`z\"<>\\\n\xff";
    let list =
        FileDragPaths::new([(PathBuf::from(std::ffi::OsStr::from_bytes(raw)), false)]).uri_list();
    assert_eq!(
        list,
        "file:///tmp/a%3Bb%23c%25d%3Fe%20f+g=h&i,j'k(l)m*n!o$p~q@r:s%5Bt%5Du%7Bv%7Dw%7Cx%5Ey%60z%22%3C%3E%5C%0A%FF\r\n"
    );
}

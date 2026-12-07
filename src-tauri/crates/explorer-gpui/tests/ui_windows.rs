//! Several workspace windows (#2022 batch G), on `gpui_kit::test`'s headless
//! platform (its windows are not OS windows). Mirrors
//! `e2e/new-window-address-bar-focus.spec.ts`,
//! `e2e-tauri/specs/new-window-address-selection.spec.ts`,
//! `e2e-tauri/specs/git-watch-window-lifetime.spec.ts` and the cross-window
//! drag fixes (`7880e21fc`, `62370dd2b`, `6c9d750f5`): each test asserts what
//! the user sees in each window and what is on disk.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::navigation::ViewMode;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::{AppState, BlockingPool};
use explorer_gpui::ui::pane::ToastKind;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, MouseButton, Pixels, Point,
    TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    watcher: ManualWatcher,
}

fn s(p: &Path) -> String {
    explorer_gpui::domain::wire::to_wire(p)
}

/// root/{alpha/, beta/, notes.txt, zeta.md}, in a window at (100, 50).
fn fixture(cx: &mut TestAppContext) -> Fixture {
    fixture_with(cx, |_| {})
}

fn fixture_with(cx: &mut TestAppContext, configure: impl FnOnce(&mut AppState)) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("alpha")).unwrap();
    fs::create_dir(root.join("beta")).unwrap();
    fs::write(root.join("notes.txt"), "notes").unwrap();
    fs::write(root.join("zeta.md"), "# zeta").unwrap();
    let start = s(&root);
    let watcher = ManualWatcher::default();
    cx.executor().allow_parking();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        configure(&mut state);
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: point(px(100.), px(50.)),
            size: size(px(1000.), px(700.)),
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
    common::settle(cx, fx.handle, 3);
    fx
}

fn settle(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    common::settle(cx, handle, 3);
}

fn keys(cx: &mut TestAppContext, handle: AnyWindowHandle, keystrokes: &str) {
    cx.simulate_keystrokes(handle, keystrokes);
    settle(cx, handle);
}

fn type_text(cx: &mut TestAppContext, handle: AnyWindowHandle, text: &str) {
    cx.update_window(handle, |_, w, cx| w.input(text, cx))
        .unwrap();
    settle(cx, handle);
}

fn press(cx: &mut TestAppContext, handle: AnyWindowHandle, key: &str) {
    cx.update_window(handle, |_, w, cx| w.press(key, cx))
        .unwrap();
    settle(cx, handle);
}

fn run(cx: &mut TestAppContext, handle: AnyWindowHandle, id: CommandId) {
    cx.dispatch_action(handle, Run(id));
    settle(cx, handle);
}

fn path_of(cx: &mut TestAppContext, ws: &Entity<WorkspaceView>) -> String {
    ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).state.path().to_string()
    })
}

fn names_in(cx: &mut TestAppContext, ws: &Entity<WorkspaceView>) -> Vec<String> {
    ws.read_with(cx, |ws, cx| {
        let st = &ws.active_pane().read(cx).state;
        (0..st.len())
            .map(|i| explorer_gpui::domain::paths::basename(&st.path_at(i)).to_string())
            .collect()
    })
}

fn view_of(cx: &mut TestAppContext, ws: &Entity<WorkspaceView>) -> ViewMode {
    ws.read_with(cx, |ws, cx| ws.active_pane().read(cx).state.view)
}

fn toasts(cx: &mut TestAppContext, ws: &Entity<WorkspaceView>) -> Vec<(ToastKind, String)> {
    ws.read_with(cx, |ws, _| ws.toasts())
}

fn address(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    ws: &Entity<WorkspaceView>,
) -> Option<(String, std::ops::Range<usize>, bool)> {
    let ws = ws.clone();
    cx.update_window(handle, |_, w, cx| {
        let ws = ws.read(cx);
        ws.address_field(cx)
            .map(|(text, range)| (text, range, ws.address_focused(w, cx)))
    })
    .unwrap()
}

fn bounds_of(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Bounds<Pixels> {
    cx.update_window(handle, |_, w, _| w.bounds()).unwrap()
}

/// The window Ctrl+N (or any command) opened after `known`.
fn new_window(
    cx: &mut TestAppContext,
    known: &[AnyWindowHandle],
) -> (AnyWindowHandle, Entity<WorkspaceView>) {
    let handle = cx
        .windows()
        .into_iter()
        .find(|h| !known.contains(h))
        .expect("a new window opened");
    let ws = cx
        .update(|cx| ui::workspace_of(handle, cx))
        .expect("the new window holds a workspace");
    (handle, ws)
}

fn navigate(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    ws: &Entity<WorkspaceView>,
    p: &Path,
) {
    let target = s(p);
    ws.update(cx, |ws, cx| ws.navigate_active(&target, cx));
    settle(cx, handle);
}

/// `new-window-address-selection.spec.ts` "the actual New Window shortcut
/// selects its inherited path" with `52d0022ae` and `b4eaa1212`: Ctrl+N opens
/// a window on the active pane's folder in its view, at the opener's size
/// offset 30 px, with the whole path selected in a focused address bar. The
/// opener keeps its folder and has no field open.
#[gpui_kit::test]
fn ctrl_n_opens_this_folder_and_view_with_the_path_selected(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    fs::write(alpha.join("inside.txt"), "x").unwrap();
    navigate(cx, fx.handle, &fx.ws, &alpha);
    run(cx, fx.handle, CommandId::ViewList);
    // The setting says Details again: the new window follows the pane it
    // was opened from, not the default.
    cx.update(|cx| AppState::update_settings(cx, |s| s.set_view_mode(ViewMode::Details)));
    settle(cx, fx.handle);
    assert_eq!(view_of(cx, &fx.ws), ViewMode::List);

    keys(cx, fx.handle, "ctrl-n");
    let (child, child_ws) = new_window(cx, &[fx.handle]);
    settle(cx, child);
    let want = s(&alpha);
    assert_eq!(path_of(cx, &child_ws), want);
    assert_eq!(names_in(cx, &child_ws), ["inside.txt"]);
    assert_eq!(view_of(cx, &child_ws), ViewMode::List);
    assert_eq!(
        address(cx, child, &child_ws),
        Some((want.clone(), 0..want.len(), true)),
        "the whole path is selected in a focused field"
    );
    let parent = bounds_of(cx, fx.handle);
    let opened = bounds_of(cx, child);
    assert_eq!(opened.size, parent.size);
    assert_eq!(
        opened.origin,
        point(parent.origin.x + px(30.), parent.origin.y + px(30.))
    );

    assert_eq!(path_of(cx, &fx.ws), want);
    assert_eq!(
        address(cx, fx.handle, &fx.ws),
        None,
        "the opener is untouched"
    );
}

/// Typing replaces the selected path, Enter navigates the new window only,
/// and Ctrl+L then shows the new folder (`new-window-address-bar-focus`).
#[gpui_kit::test]
fn typing_over_the_selection_navigates_only_the_new_window(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, fx.handle, "ctrl-n");
    let (child, child_ws) = new_window(cx, &[fx.handle]);
    settle(cx, child);
    let beta = s(&fx.root.join("beta"));
    type_text(cx, child, &beta);
    assert_eq!(
        address(cx, child, &child_ws).map(|(t, r, f)| (t, r.start, f)),
        Some((beta.clone(), beta.len(), true)),
        "the typed text replaced the whole path"
    );
    press(cx, child, "enter");
    assert_eq!(path_of(cx, &child_ws), beta);
    assert_eq!(address(cx, child, &child_ws), None);
    assert_eq!(path_of(cx, &fx.ws), s(&fx.root));
    keys(cx, child, "ctrl-l");
    assert_eq!(
        address(cx, child, &child_ws).map(|(t, _, f)| (t, f)),
        Some((beta, true))
    );
}

/// "delayed initial navigation selects the requested path once and
/// preserves subsequent typing": typing starts before the first listing
/// lands, and the listing landing later neither reselects the path nor
/// takes focus from the field.
#[gpui_kit::test]
fn a_late_first_listing_keeps_what_was_typed(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| cx.global_mut::<AppState>().listing_latency = Duration::from_secs(2));
    cx.dispatch_action(fx.handle, Run(CommandId::NewWindow));
    let (child, child_ws) = new_window(cx, &[fx.handle]);
    assert!(names_in(cx, &child_ws).is_empty(), "still listing");
    let beta = s(&fx.root.join("beta"));
    cx.update_window(child, |_, w, cx| w.input(&beta, cx))
        .unwrap();
    cx.executor().advance_clock(Duration::from_secs(3));
    settle(cx, child);
    assert_eq!(names_in(cx, &child_ws).len(), 4, "the listing landed");
    assert_eq!(
        address(cx, child, &child_ws),
        Some((beta.clone(), beta.len()..beta.len(), true)),
        "typing and caret survive the late listing"
    );
}

/// The launch window (not opened by New Window) does not grab the address
/// bar; with the address bar hidden a new window opens without a field
/// (Ctrl+L is retired there too).
#[gpui_kit::test]
fn only_new_windows_with_an_address_bar_focus_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    assert_eq!(address(cx, fx.handle, &fx.ws), None);
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_address_bar = false));
    settle(cx, fx.handle);
    keys(cx, fx.handle, "ctrl-n");
    let (child, child_ws) = new_window(cx, &[fx.handle]);
    settle(cx, child);
    assert_eq!(address(cx, child, &child_ws), None);
    assert_eq!(names_in(cx, &child_ws).len(), 4);
}

/// `window-title.spec.ts` per window: each window's title follows its own
/// active folder.
#[gpui_kit::test]
fn each_window_title_follows_its_own_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, fx.handle, "ctrl-n");
    let (child, child_ws) = new_window(cx, &[fx.handle]);
    settle(cx, child);
    press(cx, child, "escape");
    navigate(cx, child, &child_ws, &fx.root.join("beta"));
    navigate(cx, fx.handle, &fx.ws, &fx.root.join("alpha"));
    let title = |cx: &mut TestAppContext, h: AnyWindowHandle| {
        gpui_kit::VisualTestContext::from_window(h, cx).window_title()
    };
    assert_eq!(title(cx, child).as_deref(), Some("beta - Tauri Explorer"));
    assert_eq!(
        title(cx, fx.handle).as_deref(),
        Some("alpha - Tauri Explorer")
    );
}

/// Closing a window retires what it owned (`git-watch-window-lifetime`
/// "drops a leaked native observation when its source window is
/// destroyed"): its folder watch and its repository watch let go, and the
/// surviving window still navigates and lists. Its history client goes too:
/// the other window has nothing of the closed one's to undo.
#[gpui_kit::test]
fn closing_a_window_releases_its_watches_and_the_other_keeps_working(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |state| state.settings.show_git_status = true);
    let repo = fx.root.join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "--quiet"]);
    fs::write(repo.join("tracked.txt"), "x").unwrap();
    keys(cx, fx.handle, "ctrl-n");
    let (child, child_ws) = new_window(cx, &[fx.handle]);
    settle(cx, child);
    press(cx, child, "escape");
    navigate(cx, child, &child_ws, &repo);
    assert!(
        fx.watcher.live(&repo) >= 2,
        "the folder and its repository are watched"
    );

    cx.update_window(child, |_, w, _| w.remove_window())
        .unwrap();
    drop(child_ws);
    settle(cx, fx.handle);
    assert_eq!(
        fx.watcher.live(&repo),
        0,
        "the closed window let go of its watches"
    );
    assert!(cx.update(|cx| ui::workspace_of(child, cx)).is_none());

    navigate(cx, fx.handle, &fx.ws, &repo);
    assert_eq!(names_in(cx, &fx.ws), ["tracked.txt"]);
    assert!(
        fx.watcher.live(&repo) >= 1,
        "the surviving window watches it now"
    );
    fs::write(repo.join("later.txt"), "y").unwrap();
    fx.watcher.changed(&repo);
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx, fx.handle);
    assert_eq!(names_in(cx, &fx.ws), ["later.txt", "tracked.txt"]);
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// The window-local centre of `id` in window `handle`.
fn centre(cx: &mut TestAppContext, handle: AnyWindowHandle, id: String) -> Point<Pixels> {
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.find(id).bounds().center()
    })
    .unwrap()
}

fn entry_id(p: &Path) -> String {
    format!("entry-{}", s(p))
}

/// Starts a row drag in window `from` (press and move past the threshold)
/// and releases it over `target` in window `to`.
fn drag_across(
    cx: &mut TestAppContext,
    from: AnyWindowHandle,
    source: &Path,
    to: AnyWindowHandle,
    target: Point<Pixels>,
) {
    let start = centre(cx, from, entry_id(source));
    cx.update_window(from, |_, w, cx| {
        w.pointer_move(start, None, cx);
        w.pointer_down(start, MouseButton::Left, cx);
        w.pointer_move(
            point(start.x + px(20.), start.y + px(20.)),
            Some(MouseButton::Left),
            cx,
        );
    })
    .unwrap();
    cx.update_window(to, |_, w, cx| {
        w.pointer_move(target, Some(MouseButton::Left), cx);
        w.pointer_up(target, MouseButton::Left, cx);
    })
    .unwrap();
}

/// Two windows on `root` and `root/beta`.
fn two_windows(cx: &mut TestAppContext, fx: &Fixture) -> (AnyWindowHandle, Entity<WorkspaceView>) {
    keys(cx, fx.handle, "ctrl-n");
    let (child, child_ws) = new_window(cx, &[fx.handle]);
    settle(cx, child);
    press(cx, child, "escape");
    navigate(cx, child, &child_ws, &fx.root.join("beta"));
    (child, child_ws)
}

/// `7880e21fc` / `6c9d750f5` / `62370dd2b`: a row dragged from one window
/// onto another window's listing moves there; both listings show it, both
/// windows report it, and either window's Ctrl+Z undoes it.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn a_drag_between_windows_moves_and_either_window_undoes_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let (child, child_ws) = two_windows(cx, &fx);
    let target = centre(cx, child, format!("pane-{}", 1));
    drag_across(cx, fx.handle, &fx.root.join("notes.txt"), child, target);
    settle(cx, child);
    settle(cx, fx.handle);
    assert!(
        fx.root.join("beta/notes.txt").is_file(),
        "moved, not copied"
    );
    assert!(!fx.root.join("notes.txt").exists());
    assert_eq!(names_in(cx, &child_ws), ["notes.txt"]);
    assert!(
        !names_in(cx, &fx.ws).contains(&"notes.txt".to_string()),
        "the source window re-read its folder"
    );
    let moved = (ToastKind::Info, "Moved 1 item to beta".to_string());
    assert!(
        toasts(cx, &child_ws).contains(&moved),
        "{:?}",
        toasts(cx, &child_ws)
    );
    assert!(
        toasts(cx, &fx.ws).contains(&moved),
        "{:?}",
        toasts(cx, &fx.ws)
    );

    // The source window undoes what its drag did in the other window.
    keys(cx, fx.handle, "ctrl-z");
    assert!(
        fx.root.join("notes.txt").is_file(),
        "undone from the source window"
    );
    assert!(!fx.root.join("beta/notes.txt").exists());
    assert_eq!(names_in(cx, &child_ws), Vec::<String>::new());
    // And the destination window redoes it.
    keys(cx, child, "ctrl-y");
    assert!(
        fx.root.join("beta/notes.txt").is_file(),
        "redone from the destination"
    );
}

/// The same drag reaching the other window as an OS file drop (GPUI
/// promotes a drag that leaves its window) copies, as every OS drop does
/// (a path match cannot prove it is ours, #1283), but it is recognised as
/// this app's drag: the window it came from can undo it. A drop of the same
/// paths after the drag ended is an ordinary external copy.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn an_os_drop_of_our_own_drag_is_shared_with_its_window(cx: &mut TestAppContext) {
    use gpui_kit::{ExternalPaths, FileDropEvent, PlatformInput};
    let fx = fixture(cx);
    let (child, child_ws) = two_windows(cx, &fx);
    let source = fx.root.join("zeta.md");
    let start = centre(cx, fx.handle, entry_id(&source));
    let target = centre(cx, child, format!("pane-{}", 1));
    let drop_files = |cx: &mut TestAppContext, files: Vec<PathBuf>| {
        // GPUI ignores drops while the window's last input was a key (a
        // file drop does not switch it back to the mouse); the user moved
        // the pointer since pressing Escape there.
        cx.update_window(child, |_, w, cx| {
            w.pointer_move(target, Some(MouseButton::Left), cx)
        })
        .unwrap();
        let mut vcx = gpui_kit::VisualTestContext::from_window(child, cx);
        vcx.simulate_event(FileDropEvent::Entered {
            position: target,
            paths: ExternalPaths(files.into_iter().collect()),
        });
        vcx.simulate_event(FileDropEvent::Submit { position: target });
        settle(cx, child);
        settle(cx, fx.handle);
    };
    // The drag starts in the first window...
    cx.update_window(fx.handle, |_, w, cx| {
        w.pointer_move(start, None, cx);
        w.pointer_down(start, MouseButton::Left, cx);
        w.pointer_move(
            point(start.x + px(20.), start.y),
            Some(MouseButton::Left),
            cx,
        );
        // GPUI hands a drag that leaves its window to the OS and holds no
        // in-app drag any more (the test platform refuses the hand-over, so
        // drop the in-app drag the way an exit does).
        w.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Exited), cx);
    })
    .unwrap();
    // ...and arrives in the other as plain paths.
    drop_files(cx, vec![source.clone()]);
    assert!(fx.root.join("beta/zeta.md").is_file());
    assert!(source.is_file(), "an OS drop never moves the original");
    assert!(
        toasts(cx, &fx.ws).contains(&(ToastKind::Info, "Copied 1 item to beta".into())),
        "the window it came from hears the outcome: {:?}",
        toasts(cx, &fx.ws)
    );
    keys(cx, fx.handle, "ctrl-z");
    assert!(
        !fx.root.join("beta/zeta.md").exists(),
        "undone from the source window"
    );
    assert!(source.is_file());

    // The drag is over: a later drop of the same file is another app's.
    cx.update_window(fx.handle, |_, w, cx| w.pointer_move(start, None, cx))
        .unwrap();
    drop_files(cx, vec![source.clone()]);
    assert!(
        source.is_file(),
        "an external drop never moves the original"
    );
    assert!(fx.root.join("beta/zeta.md").is_file(), "it copied");
    assert_eq!(names_in(cx, &child_ws), ["zeta.md"]);
    keys(cx, fx.handle, "ctrl-z");
    assert!(
        fx.root.join("beta/zeta.md").is_file(),
        "another app's drop is not the first window's to undo"
    );
}

/// Starts a row drag of `source` in window `from` and lets GPUI hand it to
/// the OS (see `an_os_drop_of_our_own_drag_is_shared_with_its_window`).
fn drag_out(cx: &mut TestAppContext, from: AnyWindowHandle, source: &Path) {
    use gpui_kit::{FileDropEvent, PlatformInput};
    let start = centre(cx, from, entry_id(source));
    cx.update_window(from, |_, w, cx| {
        w.pointer_move(start, None, cx);
        w.pointer_down(start, MouseButton::Left, cx);
        w.pointer_move(
            point(start.x + px(20.), start.y),
            Some(MouseButton::Left),
            cx,
        );
        w.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Exited), cx);
    })
    .unwrap();
}

/// Drops `files` from the OS at `target` in window `to`.
fn os_drop(
    cx: &mut TestAppContext,
    to: AnyWindowHandle,
    target: Point<Pixels>,
    files: Vec<PathBuf>,
) {
    use gpui_kit::{ExternalPaths, FileDropEvent};
    cx.update_window(to, |_, w, cx| {
        w.pointer_move(target, Some(MouseButton::Left), cx)
    })
    .unwrap();
    let mut vcx = gpui_kit::VisualTestContext::from_window(to, cx);
    vcx.simulate_event(FileDropEvent::Entered {
        position: target,
        paths: ExternalPaths(files.into_iter().collect()),
    });
    vcx.simulate_event(FileDropEvent::Submit { position: target });
}

/// Review finding (the WebView's #1283 in another form): a drag of ours
/// that ended outside the app leaves no proof it ended, so a later drop of
/// the same files from another app matched it by path and moved the
/// original. Paths alone never grant a move.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn a_path_match_never_turns_a_foreign_drop_into_a_move(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let (child, _child_ws) = two_windows(cx, &fx);
    let source = fx.root.join("zeta.md");
    drag_out(cx, fx.handle, &source);
    // The drag ended on the desktop; the same file now comes from another
    // app with the button held throughout.
    let target = centre(cx, child, "pane-1".to_string());
    os_drop(cx, child, target, vec![source.clone()]);
    settle(cx, child);
    settle(cx, fx.handle);
    assert!(source.is_file(), "the original stays");
    assert!(fx.root.join("beta/zeta.md").is_file(), "copied");
}

/// Review finding: an OS drop on a folder row went to the pane's folder.
/// It goes into the folder under the pointer, as an in-window drop does.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn an_os_drop_on_a_folder_row_goes_into_that_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, fx.handle, "ctrl-n");
    let (child, _) = new_window(cx, &[fx.handle]);
    settle(cx, child);
    press(cx, child, "escape");
    let outside = tempfile::tempdir().unwrap();
    let file = fs::canonicalize(outside.path()).unwrap().join("ext.txt");
    fs::write(&file, "x").unwrap();
    let beta = centre(cx, child, entry_id(&fx.root.join("beta")));
    os_drop(cx, child, beta, vec![file.clone()]);
    settle(cx, child);
    assert!(
        fx.root.join("beta/ext.txt").is_file(),
        "into the row's folder"
    );
    assert!(!fx.root.join("ext.txt").exists());
}

/// Recheck finding: a row dragged out of its window and back into its own
/// folder arrives as an OS drop of our own drag. It is a no-op, never a
/// "notes - Copy.txt".
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn a_drag_out_and_back_into_its_own_folder_changes_nothing(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let before = names_in(cx, &fx.ws);
    let source = fx.root.join("notes.txt");
    drag_out(cx, fx.handle, &source);
    let target = centre(cx, fx.handle, "pane-1".to_string());
    os_drop(cx, fx.handle, target, vec![source.clone()]);
    settle(cx, fx.handle);
    assert_eq!(names_in(cx, &fx.ws), before);
}

/// A closed window's history goes with it (`file-history-lifetime`): the
/// window left behind has nothing of the closed one's to undo, and the
/// closed window's work stays done.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn a_closed_windows_history_is_not_undone_from_another(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let (child, child_ws) = two_windows(cx, &fx);
    let notes = fx.root.join("notes.txt");
    child_ws.update(cx, |ws, cx| ws.navigate_active(&s(&fx.root), cx));
    settle(cx, child);
    let to_alpha = centre(cx, child, entry_id(&fx.root.join("alpha")));
    drag_across(cx, child, &notes, child, to_alpha);
    settle(cx, child);
    assert!(
        fx.root.join("alpha/notes.txt").is_file(),
        "moved in the child"
    );
    cx.update_window(child, |_, w, _| w.remove_window())
        .unwrap();
    drop(child_ws);
    settle(cx, fx.handle);
    keys(cx, fx.handle, "ctrl-z");
    assert!(
        fx.root.join("alpha/notes.txt").is_file(),
        "the closed window's move is not the other window's to undo"
    );
    assert!(toasts(cx, &fx.ws).contains(&(ToastKind::Error, "Nothing to undo".into())));
}

/// A window's file-history session ends when the window closes, even while
/// something still holds its workspace view (`docs/lessons/2022-gpui-window-close-vs-release.md`):
/// its owner retires, so its pending conflict prompts cancel.
#[gpui_kit::test]
fn closing_a_window_retires_its_session_while_its_view_is_still_held(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let owner = cx
        .update_window(fx.handle, |_, w, cx| ui::mutations::session(w, cx).owner)
        .unwrap();
    assert!(owner.active());
    // `fx.ws` is a strong handle: the view outlives its window.
    cx.update_window(fx.handle, |_, w, _| w.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(fx.ws.read_with(cx, |_, _| true), "the view is still alive");
    assert!(!owner.active(), "the closed window's session retired");
}

/// The keyboard focus ring's modality is each window's own, as each
/// WebView window keeps its own `:focus-visible` state: moving the cursor
/// from the keyboard in one window shows the ring there, not in the other.
#[gpui_kit::test]
fn a_key_press_shows_the_focus_ring_only_in_its_own_window(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, fx.handle, "ctrl-n");
    let (child, _child_ws) = new_window(cx, &[fx.handle]);
    settle(cx, child);
    press(cx, child, "escape");
    settle(cx, child);
    let ring = |cx: &mut TestAppContext, h: AnyWindowHandle| {
        cx.update_window(h, |_, w, _| w.try_find("focus-ring").is_some())
            .unwrap()
    };
    // A pointer press in each leaves both without a ring.
    let notes = |root: &Path| -> gpui_kit::SharedString {
        format!("entry-{}", s(&root.join("notes.txt"))).into()
    };
    for h in [fx.handle, child] {
        cx.update_window(h, |_, w, cx| w.click(notes(&fx.root), cx))
            .unwrap();
        settle(cx, h);
    }
    assert!(!ring(cx, fx.handle) && !ring(cx, child));
    press(cx, child, "down");
    settle(cx, child);
    settle(cx, fx.handle);
    assert!(ring(cx, child), "the keyboard moved the child's cursor");
    assert!(
        !ring(cx, fx.handle),
        "the other window keeps its own modality"
    );
}

/// `pane-session-lifecycle.spec.ts` "pane close and restore retains working
/// navigation": closing a split pane with Ctrl+W and pressing Ctrl+Shift+T
/// restores the pane back into the same tab (not a new tab) at its saved
/// folder with working navigation.
#[gpui_kit::test]
fn pane_close_and_restore_rejoins_split_with_working_navigation(cx: &mut TestAppContext) {
    for mode in [ViewMode::Details, ViewMode::List, ViewMode::Tiles] {
        let fx = fixture(cx);
        let alpha = fx.root.join("alpha");
        fs::write(alpha.join("inside.txt"), "x").unwrap();
        let mode_cmd = match mode {
            ViewMode::Details => CommandId::ViewDetails,
            ViewMode::List => CommandId::ViewList,
            ViewMode::Tiles => CommandId::ViewTiles,
        };
        run(cx, fx.handle, mode_cmd);
        run(cx, fx.handle, CommandId::NewPane);
        assert_eq!(
            fx.ws.read_with(cx, |ws, _| ws.workspace().active_tab().panes().len()),
            2,
            "{mode:?}: split created two panes"
        );
        navigate(cx, fx.handle, &fx.ws, &alpha);
        assert_eq!(names_in(cx, &fx.ws), ["inside.txt"]);

        keys(cx, fx.handle, "ctrl-w");
        assert_eq!(
            fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
            1,
            "{mode:?}: tab stays open"
        );
        assert_eq!(
            fx.ws.read_with(cx, |ws, _| ws.workspace().active_tab().panes().len()),
            1,
            "{mode:?}: split pane closed"
        );

        keys(cx, fx.handle, "ctrl-shift-t");
        assert_eq!(
            fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
            1,
            "{mode:?}: pane restored into the same tab, not a new tab"
        );
        assert_eq!(
            fx.ws.read_with(cx, |ws, _| ws.workspace().active_tab().panes().len()),
            2,
            "{mode:?}: split restored to two panes"
        );
        assert_eq!(path_of(cx, &fx.ws), s(&alpha));
        assert_eq!(names_in(cx, &fx.ws), ["inside.txt"]);
        assert_eq!(view_of(cx, &fx.ws), mode);

        run(cx, fx.handle, CommandId::GoUp);
        assert_eq!(path_of(cx, &fx.ws), s(&fx.root));
    }
}

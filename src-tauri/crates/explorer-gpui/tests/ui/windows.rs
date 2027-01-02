//! Several workspace windows (#2022 batch G), on `gpui_kit::test`'s headless
//! platform (its windows are not OS windows). Mirrors
//! `e2e/new-window-address-bar-focus.spec.ts`,
//! `e2e-tauri/specs/new-window-address-selection.spec.ts`,
//! `e2e-tauri/specs/git-watch-window-lifetime.spec.ts` and the cross-window
//! drag fixes (`7880e21fc`, `62370dd2b`, `6c9d750f5`): each test asserts what
//! the user sees in each window and what is on disk.

use crate::common;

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
#[cfg(target_os = "linux")]
use gpui_kit::test::TestEventExt as _;
use gpui_kit::test::TestWindowExt as _;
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
    common::wire(p)
}

/// root/{alpha/, beta/, notes.txt, zeta.md}, in a window at (100, 50).
fn fixture(cx: &mut TestAppContext) -> Fixture {
    fixture_with(cx, |_| {})
}

fn fixture_with(cx: &mut TestAppContext, configure: impl FnOnce(&mut AppState)) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("alpha")).unwrap();
    fs::create_dir(root.join("beta")).unwrap();
    fs::write(root.join("notes.txt"), "notes").unwrap();
    fs::write(root.join("zeta.md"), "# zeta").unwrap();
    let start = s(&root);
    let watcher = ManualWatcher::default();
    cx.executor().allow_parking();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.settings.confirm_delete = true;
        state.settings.new_tab_home = false;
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
    cx.dispatch_action(handle, Run::keys(id));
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
    cx.dispatch_action(fx.handle, Run::keys(CommandId::NewWindow));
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
    let title = |cx: &mut TestAppContext, h: AnyWindowHandle| {
        gpui_kit::VisualTestContext::from_window(h, cx).window_title()
    };
    // R:state-11: every window carries its folder's title from creation,
    // before any navigation.
    // The fixture's root is home, which titles as `~`.
    let root_title = "~ - Tauri Explorer".to_string();
    assert_eq!(title(cx, fx.handle).as_deref(), Some(root_title.as_str()));
    keys(cx, fx.handle, "ctrl-n");
    let (child, child_ws) = new_window(cx, &[fx.handle]);
    settle(cx, child);
    assert_eq!(title(cx, child).as_deref(), Some(root_title.as_str()));
    press(cx, child, "escape");
    navigate(cx, child, &child_ws, &fx.root.join("beta"));
    navigate(cx, fx.handle, &fx.ws, &fx.root.join("alpha"));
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
#[cfg(target_os = "linux")]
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
#[cfg(target_os = "linux")]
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
        // The platform's own sequence, straight after the Escape pressed
        // there (the vendored gpui-pre's FileDrop modality patch).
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
    // Undoing a copy trashes the copy: into the sandbox's trash only
    // (`docs/lessons/2022-gpui-tests-trash-topdir.md`).
    common::sandbox::assert_trashed_privately(&fx.root);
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
#[cfg(target_os = "linux")]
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
#[cfg(target_os = "linux")]
fn os_drop(
    cx: &mut TestAppContext,
    to: AnyWindowHandle,
    target: Point<Pixels>,
    files: Vec<PathBuf>,
) {
    use gpui_kit::{ExternalPaths, FileDropEvent};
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
    let file = explorer_gpui::domain::wire::canonicalize(outside.path())
        .unwrap()
        .join("ext.txt");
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

/// A view that outlives its closed window and records its session late
/// (what `WorkspaceView::persist_session` does on a pane event) does not put
/// the dead window back: the next launch restores only the open window.
#[gpui_kit::test]
fn a_closed_windows_late_session_record_does_not_revive_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let beta = root.join("beta");
    fs::create_dir(&beta).unwrap();
    let store = root.join("gpui-state.json");
    let first = launch(cx, &store, &root);
    let (main, main_ws) = first[0].clone();
    keys(cx, main, "ctrl-n");
    let (child, child_ws) = new_window(cx, &[main]);
    settle(cx, child);
    press(cx, child, "escape");
    navigate(cx, child, &child_ws, &beta);
    let main_client = main_ws.read_with(cx, |ws, _| ws.client_id());

    // `main_ws` is a strong handle: the view outlives its window.
    cx.update_window(main, |_, w, _| w.remove_window()).unwrap();
    settle(cx, child);
    cx.update(|cx| {
        let late = main_ws.read(cx).capture_window(cx);
        AppState::record_window_session(main_client, late, cx);
    });
    settle(cx, child);

    let saved = explorer_gpui::model::store::Store::load(&store);
    assert_eq!(saved.session.len(), 1, "only the open window is kept");
    assert_eq!(saved.session[0].active_path(), s(&beta));
    drop(child_ws);
    cx.update(|cx| cx.shutdown());
    let mut next = cx.new_app();
    let restored = launch(&mut next, &store, &root);
    assert_eq!(restored.len(), 1);
    assert_eq!(path_of(&mut next, &restored[0].1), s(&beta));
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
            ViewMode::Images => CommandId::ViewImages,
        };
        run(cx, fx.handle, mode_cmd);
        run(cx, fx.handle, CommandId::NewPane);
        assert_eq!(
            fx.ws
                .read_with(cx, |ws, _| ws.workspace().active_tab().panes().len()),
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
            fx.ws
                .read_with(cx, |ws, _| ws.workspace().active_tab().panes().len()),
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
            fx.ws
                .read_with(cx, |ws, _| ws.workspace().active_tab().panes().len()),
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

/// `pane-session-lifecycle.spec.ts` "restored inactive tab loads its saved
/// path on first activation": a restored inactive tab stays deferred until
/// clicked, then loads its saved directory and keeps navigation across tab
/// switches in every view mode.
#[gpui_kit::test]
fn restored_inactive_tab_loads_on_first_activation_across_views(cx: &mut TestAppContext) {
    use explorer_gpui::domain::window_session::{SavedTab, SavedWindow};
    for mode in [ViewMode::Details, ViewMode::List, ViewMode::Tiles] {
        let dir = tempfile::tempdir().unwrap();
        let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
        let docs = root.join("Documents");
        let project = docs.join("project");
        fs::create_dir_all(&project).unwrap();
        fs::write(root.join("readme.txt"), "home").unwrap();
        fs::write(docs.join("report.pdf"), "pdf").unwrap();
        fs::write(project.join("package.json"), "{}").unwrap();
        let watcher = ManualWatcher::default();
        cx.executor().allow_parking();
        let opened = cx.update(|cx| {
            let mut state = AppState::new(None);
            state.settings.new_tab_home = false;
            state.blocking = BlockingPool::Executor;
            state.home = s(&root);
            state.watcher = Rc::new(watcher.clone());
            state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
            state.store.session = vec![SavedWindow {
                tabs: vec![
                    SavedTab::single(s(&root), None),
                    SavedTab::single(s(&docs), None),
                ],
                active_tab: 0,
                frame: None,
            }];
            ui::init(state, cx);
            cx.set_reduce_motion(true);
            ui::open_session_windows(None, cx)
        });
        assert_eq!(opened.len(), 1);
        let (handle, ws) = opened.into_iter().next().unwrap();
        settle(cx, handle);

        assert_eq!(names_in(cx, &ws), ["Documents", "readme.txt"]);
        let inactive_pane = ws.read_with(cx, |ws, _| ws.workspace().tabs()[1].active);
        let loaded_before = ws.read_with(cx, |ws, cx| {
            ws.pane(inactive_pane).unwrap().read(cx).is_loaded()
        });
        assert!(
            !loaded_before,
            "{mode:?}: restored inactive tab stays deferred before first activation"
        );
        assert_eq!(
            watcher.live(&docs),
            0,
            "{mode:?}: deferred tab acquires no directory watch before activation"
        );

        cx.update_window(handle, |_, w, cx| w.click(("tab", 1usize), cx))
            .unwrap();
        settle(cx, handle);
        let mode_cmd = match mode {
            ViewMode::Details => CommandId::ViewDetails,
            ViewMode::List => CommandId::ViewList,
            ViewMode::Tiles => CommandId::ViewTiles,
            ViewMode::Images => CommandId::ViewImages,
        };
        run(cx, handle, mode_cmd);
        assert_eq!(view_of(cx, &ws), mode);
        assert_eq!(path_of(cx, &ws), s(&docs));
        assert_eq!(names_in(cx, &ws), ["project", "report.pdf"]);
        assert!(
            watcher.live(&docs) >= 1,
            "{mode:?}: watch starts on activation"
        );

        navigate(cx, handle, &ws, &project);
        assert_eq!(names_in(cx, &ws), ["package.json"]);

        cx.update_window(handle, |_, w, cx| w.click(("tab", 0usize), cx))
            .unwrap();
        settle(cx, handle);
        assert_eq!(names_in(cx, &ws), ["Documents", "readme.txt"]);

        cx.update_window(handle, |_, w, cx| w.click(("tab", 1usize), cx))
            .unwrap();
        settle(cx, handle);
        assert_eq!(path_of(cx, &ws), s(&project));
        assert_eq!(names_in(cx, &ws), ["package.json"]);
    }
}

/// `pane-session-lifecycle.spec.ts` "restored split tab loads both panes and
/// survives tab remount": an inactive restored split tab loads both panes on
/// activation, focuses its saved active leaf, and keeps both across switches.
#[gpui_kit::test]
fn restored_split_tab_loads_both_panes_and_survives_tab_switch(cx: &mut TestAppContext) {
    use explorer_gpui::domain::pane_tree::Axis;
    use explorer_gpui::domain::window_session::{SavedLeaf, SavedNode, SavedTab, SavedWindow};
    for mode in [ViewMode::Details, ViewMode::List, ViewMode::Tiles] {
        let dir = tempfile::tempdir().unwrap();
        let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
        let docs = root.join("Documents");
        let downloads = root.join("Downloads");
        fs::create_dir(&docs).unwrap();
        fs::create_dir(&downloads).unwrap();
        fs::write(root.join("readme.txt"), "home").unwrap();
        fs::write(docs.join("report.pdf"), "pdf").unwrap();
        fs::write(downloads.join("archive.zip"), "zip").unwrap();
        let watcher = ManualWatcher::default();
        cx.executor().allow_parking();
        let opened = cx.update(|cx| {
            let mut state = AppState::new(None);
            state.settings.new_tab_home = false;
            state.blocking = BlockingPool::Executor;
            state.home = s(&root);
            state.watcher = Rc::new(watcher.clone());
            state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
            state.settings.set_view_mode(mode);
            state.store.session = vec![SavedWindow {
                tabs: vec![
                    SavedTab::single(s(&root), Some(mode)),
                    SavedTab {
                        layout: SavedNode::Split {
                            axis: Axis::Row,
                            ratio: 0.5,
                            first: Box::new(SavedNode::Leaf(SavedLeaf {
                                path: s(&docs),
                                view: Some(mode),
                                git_graph: None,
                                file_view: None,
                                address_bar: None,
                                home: false,
                            })),
                            second: Box::new(SavedNode::Leaf(SavedLeaf {
                                path: s(&downloads),
                                view: Some(mode),
                                git_graph: None,
                                file_view: None,
                                address_bar: None,
                                home: false,
                            })),
                        },
                        active_leaf: 1,
                        name: None,
                    },
                ],
                active_tab: 0,
                frame: None,
            }];
            ui::init(state, cx);
            cx.set_reduce_motion(true);
            ui::open_session_windows(None, cx)
        });
        let (handle, ws) = opened.into_iter().next().unwrap();
        settle(cx, handle);

        cx.update_window(handle, |_, w, cx| w.click(("tab", 1usize), cx))
            .unwrap();
        settle(cx, handle);

        let check_split = |cx: &mut TestAppContext| {
            let panes = ws.read_with(cx, |ws, _| ws.workspace().active_tab().panes());
            assert_eq!(panes.len(), 2, "{mode:?}: two split panes");
            assert_eq!(
                path_of(cx, &ws),
                s(&downloads),
                "{mode:?}: saved active leaf"
            );
            let listed: Vec<Vec<String>> = panes
                .iter()
                .map(|id| {
                    ws.read_with(cx, |ws, cx| {
                        let st = &ws.pane(*id).unwrap().read(cx).state;
                        (0..st.len())
                            .map(|i| {
                                explorer_gpui::domain::paths::basename(&st.path_at(i)).to_string()
                            })
                            .collect()
                    })
                })
                .collect();
            assert_eq!(listed[0], ["report.pdf"], "{mode:?}: left pane loaded");
            assert_eq!(listed[1], ["archive.zip"], "{mode:?}: right pane loaded");
        };
        check_split(cx);

        cx.update_window(handle, |_, w, cx| w.click(("tab", 0usize), cx))
            .unwrap();
        settle(cx, handle);
        assert_eq!(path_of(cx, &ws), s(&root));

        cx.update_window(handle, |_, w, cx| w.click(("tab", 1usize), cx))
            .unwrap();
        settle(cx, handle);
        check_split(cx);
    }
}

/// `RM-30`, `A:164`, `0e3484c02`: live windows persist to `gpui-state.json`,
/// cold start restores every saved window, CLI path overrides the primary
/// window's active pane, and Ctrl+N child/grandchild windows skip saved-state
/// restoration and open at their opener's folder.
#[gpui_kit::test]
fn session_restores_multiple_windows_and_child_windows_skip_restore(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let alpha = root.join("alpha");
    let beta = root.join("beta");
    let gamma = root.join("gamma");
    for d in [&alpha, &beta, &gamma] {
        fs::create_dir(d).unwrap();
    }
    let store_path = root.join("gpui-state.json");
    cx.executor().allow_parking();

    // Session 1: open main window with 2 tabs (root, alpha), plus child window at beta.
    let (win1, ws1) = cx.update(|cx| {
        let mut state = AppState::new(Some(store_path.clone()));
        state.settings.new_tab_home = false;
        state.blocking = BlockingPool::Executor;
        state.home = s(&root);
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        ui::open_session_windows(None, cx)
            .into_iter()
            .next()
            .unwrap()
    });
    settle(cx, win1);
    run(cx, win1, CommandId::NewTab);
    navigate(cx, win1, &ws1, &alpha);
    keys(cx, win1, "ctrl-n");
    let (win2, ws2) = new_window(cx, &[win1]);
    settle(cx, win2);
    press(cx, win2, "escape");
    navigate(cx, win2, &ws2, &beta);

    let saved = explorer_gpui::model::store::Store::load(&store_path);
    assert_eq!(saved.session.len(), 2, "both live windows persisted");
    assert_eq!(saved.session[0].tabs.len(), 2);
    assert_eq!(saved.session[0].active_path(), s(&alpha));
    assert_eq!(saved.session[1].tabs.len(), 1);
    assert_eq!(saved.session[1].active_path(), s(&beta));

    // Copies of the two-window store for the restore half below; the real
    // quit path is `quitting_keeps_every_window_for_the_next_launch_...`.
    // Here the windows close one by one, as the user closes them.
    let quit_store = root.join("gpui-state-quit.json");
    let cli_store = root.join("gpui-state-cli.json");
    fs::copy(&store_path, &quit_store).unwrap();
    fs::copy(&store_path, &cli_store).unwrap();
    for h in [win1, win2] {
        let _ = cx.update_window(h, |_, w, _| w.remove_window());
    }
    drop((ws1, ws2));
    cx.run_until_parked();
    // Closing win1 while win2 was open updated store_path to only [win2], and
    // closing the last window (win2) preserved [win2] instead of wiping it.
    let after_close_one = explorer_gpui::model::store::Store::load(&store_path);
    assert_eq!(after_close_one.session.len(), 1);
    assert_eq!(after_close_one.session[0].active_path(), s(&beta));

    let restored = cx.update(|cx| {
        let mut state = AppState::new(Some(quit_store.clone()));
        state.settings.new_tab_home = false;
        state.blocking = BlockingPool::Executor;
        state.home = s(&root);
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        ui::open_session_windows(None, cx)
    });
    assert_eq!(
        restored.len(),
        2,
        "cold start restored both session windows"
    );
    let (r1, rws1) = &restored[0];
    let (r2, rws2) = &restored[1];
    settle(cx, *r1);
    settle(cx, *r2);
    assert_eq!(rws1.read_with(cx, |ws, _| ws.workspace().tabs().len()), 2);
    assert_eq!(path_of(cx, rws1), s(&alpha));
    assert_eq!(rws2.read_with(cx, |ws, _| ws.workspace().tabs().len()), 1);
    assert_eq!(path_of(cx, rws2), s(&beta));

    // Ctrl+N child window skips saved-state restore and opens at r2's folder (beta),
    // and grandchild from that child inherits its navigated folder (gamma) (A:164, 0e3484c02).
    keys(cx, *r2, "ctrl-n");
    let (child, child_ws) = new_window(cx, &[*r1, *r2]);
    settle(cx, child);
    assert_eq!(
        child_ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        1
    );
    assert_eq!(path_of(cx, &child_ws), s(&beta));
    press(cx, child, "escape");
    navigate(cx, child, &child_ws, &gamma);
    keys(cx, child, "ctrl-n");
    let (grandchild, grandchild_ws) = new_window(cx, &[*r1, *r2, child]);
    settle(cx, grandchild);
    assert_eq!(
        grandchild_ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        1
    );
    assert_eq!(path_of(cx, &grandchild_ws), s(&gamma));

    // CLI path overrides only the primary window's active pane on restore.
    let cli_restored = cx.update(|cx| {
        let mut state = AppState::new(Some(cli_store.clone()));
        state.settings.new_tab_home = false;
        state.blocking = BlockingPool::Executor;
        state.home = s(&root);
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        ui::open_session_windows(Some(s(&gamma)), cx)
    });
    assert_eq!(cli_restored.len(), 2);
    settle(cx, cli_restored[0].0);
    assert_eq!(path_of(cx, &cli_restored[0].1), s(&gamma));
    assert_eq!(
        cli_restored[0]
            .1
            .read_with(cx, |ws, _| ws.workspace().tabs().len()),
        2
    );
}

/// Starts the shell on `store` the way `ui::run` does: a fresh `AppState`
/// over that `gpui-state.json`, then every saved window.
fn launch(
    cx: &mut TestAppContext,
    store: &Path,
    home: &Path,
) -> Vec<(AnyWindowHandle, Entity<WorkspaceView>)> {
    cx.executor().allow_parking();
    let opened = cx.update(|cx| {
        let mut state = AppState::new(Some(store.to_path_buf()));
        state.settings.new_tab_home = false;
        state.blocking = BlockingPool::Executor;
        state.home = s(home);
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        ui::open_session_windows(None, cx)
    });
    for (h, _) in &opened {
        settle(cx, *h);
    }
    opened
}

/// Linux has no app menu, so closing windows one at a time was the only way
/// out, and each close drops that window from the saved session. Ctrl+Q
/// asks the platform to quit from any window; quitting then keeps them all
/// (`quitting_keeps_every_window_for_the_next_launch_and_pushes_no_closed_window`).
#[gpui_kit::test]
fn ctrl_q_quits_the_app_from_any_window(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let store = root.join("gpui-state.json");
    let first = launch(cx, &store, &root);
    let (main, _main_ws) = first[0].clone();
    keys(cx, main, "ctrl-n");
    let (child, _child_ws) = new_window(cx, &[main]);
    settle(cx, child);
    press(cx, child, "escape");
    assert!(!cx.quit_requested());
    keys(cx, child, "ctrl-q");
    assert!(
        cx.quit_requested(),
        "Ctrl+Q in a second window quits the app"
    );
}

fn closed_stack_len(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| AppState::get(cx).closed_tabs.records().len())
}

/// Quitting (`App::shutdown`, which releases every window in turn) keeps
/// every open window for the next launch and reopens none of them through
/// Ctrl+Shift+T: the WebView saves each window's tabs on its way out
/// (`saveStateNow`) and snapshots a closed tab only on Ctrl+W
/// (`window-tabs.svelte.ts` `removeTab`), never on quit.
#[gpui_kit::test]
fn quitting_keeps_every_window_for_the_next_launch_and_pushes_no_closed_window(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let (alpha, beta) = (root.join("alpha"), root.join("beta"));
    fs::create_dir(&alpha).unwrap();
    fs::create_dir(&beta).unwrap();
    let store = root.join("gpui-state.json");

    let first = launch(cx, &store, &root);
    let (main, main_ws) = first[0].clone();
    run(cx, main, CommandId::NewTab);
    navigate(cx, main, &main_ws, &alpha);
    keys(cx, main, "ctrl-n");
    let (child, child_ws) = new_window(cx, &[main]);
    settle(cx, child);
    press(cx, child, "escape");
    navigate(cx, child, &child_ws, &beta);
    drop((main_ws, child_ws));

    cx.update(|cx| cx.shutdown());
    cx.run_until_parked();

    let saved = explorer_gpui::model::store::Store::load(&store);
    assert_eq!(saved.session.len(), 2, "both windows kept for next launch");
    assert_eq!(saved.session[0].tabs.len(), 2);
    assert_eq!(saved.session[0].active_path(), s(&alpha));
    assert_eq!(saved.session[1].active_path(), s(&beta));
    assert!(saved.closed_tabs.is_empty(), "quitting closed no window");

    let mut next = cx.new_app();
    let restored = launch(&mut next, &store, &root);
    assert_eq!(restored.len(), 2, "next launch restored both windows");
    assert_eq!(path_of(&mut next, &restored[0].1), s(&alpha));
    assert_eq!(path_of(&mut next, &restored[1].1), s(&beta));
    assert_eq!(closed_stack_len(&mut next), 0);
    let tabs_before = restored[0]
        .1
        .read_with(&next, |ws, _| ws.workspace().tabs().len());
    keys(&mut next, restored[0].0, "ctrl-shift-t");
    assert_eq!(
        next.windows().len(),
        2,
        "Ctrl+Shift+T reopened no duplicate"
    );
    assert_eq!(
        restored[0]
            .1
            .read_with(&next, |ws, _| ws.workspace().tabs().len()),
        tabs_before
    );
}

/// Session changes (every navigation and tab switch) are not written on
/// the UI thread as they happen; a late deferred write never undoes a newer
/// save of the same file, and quitting writes the last change before the
/// process ends (`window-tabs.svelte.ts` coalesces its tab-state writes the
/// same way, with `saveStateNow` on the way out).
#[gpui_kit::test]
fn session_writes_leave_the_ui_thread_in_order_and_quitting_writes_the_last(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let (alpha, beta, gamma) = (root.join("alpha"), root.join("beta"), root.join("gamma"));
    for d in [&alpha, &beta, &gamma] {
        fs::create_dir(d).unwrap();
    }
    let store = root.join("gpui-state.json");
    let first = launch(cx, &store, &root);
    let (main, ws) = first[0].clone();
    navigate(cx, main, &ws, &alpha);
    let on_disk = |p: &Path| explorer_gpui::model::store::Store::load(p);
    assert_eq!(on_disk(&store).session[0].active_path(), s(&alpha));

    let client = ws.read_with(cx, |ws, _| ws.client_id());
    let snapshot = |cx: &mut TestAppContext, path: &Path| {
        let path = s(path);
        ws.read_with(cx, |ws, cx| ws.capture_window(cx).with_override_path(&path))
    };
    let at_beta = snapshot(cx, &beta);
    cx.update(|cx| AppState::record_window_session(client, at_beta, cx));
    assert_eq!(
        on_disk(&store).session[0].active_path(),
        s(&alpha),
        "the session change was not written on the UI thread"
    );
    // A synchronous save lands before that deferred write runs.
    let bookmark = s(&gamma);
    cx.update(|cx| {
        AppState::update_store(cx, |st| {
            st.add_bookmark(&bookmark);
        })
    });
    cx.run_until_parked();
    let saved = on_disk(&store);
    assert!(saved.is_bookmarked(&bookmark), "the newer save survived");
    assert_eq!(saved.session[0].active_path(), s(&beta));

    // Quitting right after a change still writes it.
    let at_gamma = snapshot(cx, &gamma);
    drop(ws);
    cx.update(|cx| {
        AppState::record_window_session(client, at_gamma, cx);
        cx.shutdown();
    });
    // Written before shutdown returned, not by a task the exit would race.
    let saved = on_disk(&store);
    assert_eq!(saved.session.len(), 1);
    assert_eq!(saved.session[0].active_path(), s(&gamma));
    assert!(saved.is_bookmarked(&bookmark));
}

/// W-R5: a deferred session write that fails (a file standing where its
/// folder was, for a moment) is tried again, so the change reaches the disk without another
/// change to carry it; a failing write no longer waits for the next one.
#[gpui_kit::test]
fn a_failed_session_write_is_retried_without_another_change(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let (alpha, beta) = (root.join("alpha"), root.join("beta"));
    for d in [&alpha, &beta] {
        fs::create_dir(d).unwrap();
    }
    let state_dir = root.join("state");
    fs::create_dir(&state_dir).unwrap();
    let store = state_dir.join("gpui-state.json");
    let first = launch(cx, &store, &root);
    let (main, ws) = first[0].clone();
    navigate(cx, main, &ws, &alpha);
    let on_disk = |p: &Path| explorer_gpui::model::store::Store::load(p);
    assert_eq!(on_disk(&store).session[0].active_path(), s(&alpha));

    let away = root.join("state-away");
    fs::rename(&state_dir, &away).unwrap();
    fs::write(&state_dir, "not a folder").unwrap();
    let client = ws.read_with(cx, |ws, _| ws.client_id());
    let at_beta = ws.read_with(cx, |ws, cx| {
        ws.capture_window(cx).with_override_path(&s(&beta))
    });
    cx.update(|cx| AppState::record_window_session(client, at_beta, cx));
    cx.run_until_parked();
    assert!(
        state_dir.is_file(),
        "the write failed: its folder is a file"
    );
    fs::remove_file(&state_dir).unwrap();
    fs::rename(&away, &state_dir).unwrap();
    assert_eq!(on_disk(&store).session[0].active_path(), s(&alpha));
    cx.executor()
        .advance_clock(explorer_gpui::ui::app_state::SESSION_WRITE_RETRY);
    cx.run_until_parked();
    assert_eq!(
        on_disk(&store).session[0].active_path(),
        s(&beta),
        "the failed session write was tried again"
    );
}

/// Closing the last window, by its close button or by Ctrl+W on its last
/// tab, leaves it restorable exactly once: the next launch reopens it from
/// the session, so it is not also on the closed-window stack where
/// Ctrl+Shift+T would open it a second time.
#[gpui_kit::test]
fn closing_the_last_window_leaves_it_restorable_once(cx: &mut TestAppContext) {
    for how in ["close button", "ctrl-w"] {
        let dir = tempfile::tempdir().unwrap();
        let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
        let alpha = root.join("alpha");
        fs::create_dir(&alpha).unwrap();
        let store = root.join("gpui-state.json");

        let mut app = cx.new_app();
        let first = launch(&mut app, &store, &root);
        let (main, main_ws) = first[0].clone();
        navigate(&mut app, main, &main_ws, &alpha);
        if how == "ctrl-w" {
            app.simulate_keystrokes(main, "ctrl-w");
        } else {
            app.update_window(main, |_, w, _| w.remove_window())
                .unwrap();
        }
        drop(main_ws);
        app.run_until_parked();
        assert!(app.windows().is_empty(), "{how}: the window closed");
        app.update(|cx| cx.shutdown());

        let saved = explorer_gpui::model::store::Store::load(&store);
        assert_eq!(saved.session.len(), 1, "{how}: kept for next launch");
        assert_eq!(saved.session[0].active_path(), s(&alpha));
        assert!(
            saved.closed_tabs.is_empty(),
            "{how}: not also on the closed-window stack"
        );

        let mut next = cx.new_app();
        let restored = launch(&mut next, &store, &root);
        assert_eq!(restored.len(), 1);
        assert_eq!(path_of(&mut next, &restored[0].1), s(&alpha));
        keys(&mut next, restored[0].0, "ctrl-shift-t");
        assert_eq!(next.windows().len(), 1, "{how}: no duplicate window");
        next.update(|cx| cx.shutdown());
    }
}

/// `A:122`: closing a tab in window A is immediately visible and restorable
/// via Ctrl+Shift+T in window B, preserving its split layout.
#[gpui_kit::test]
fn closing_a_tab_in_one_window_is_restorable_in_another(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let (child, child_ws) = two_windows(cx, &fx);
    let alpha = fx.root.join("alpha");
    let beta = fx.root.join("beta");

    // In main window, open a 2nd tab, navigate to alpha, split right into beta, then close the tab.
    run(cx, fx.handle, CommandId::NewTab);
    navigate(cx, fx.handle, &fx.ws, &alpha);
    run(cx, fx.handle, CommandId::SplitRight);
    navigate(cx, fx.handle, &fx.ws, &beta);
    assert_eq!(fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()), 2);
    run(cx, fx.handle, CommandId::CloseTab);
    assert_eq!(fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()), 1);

    // Child window restores the tab closed in main window with both split panes intact.
    assert_eq!(
        child_ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        1
    );
    keys(cx, child, "ctrl-shift-t");
    assert_eq!(
        child_ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        2,
        "other window restored main's closed tab"
    );
    let panes = child_ws.read_with(cx, |ws, _| ws.workspace().active_tab().panes());
    assert_eq!(panes.len(), 2, "restored split layout intact");
    let paths: Vec<String> = panes
        .iter()
        .map(|id| {
            child_ws.read_with(cx, |ws, cx| {
                ws.pane(*id).unwrap().read(cx).state.path().to_string()
            })
        })
        .collect();
    assert_eq!(paths, [s(&alpha), s(&beta)]);
}

/// `RM-29`, `d9c8e661a`, `new-window-address-selection.spec.ts` ("the actual
/// closed-window restore shortcut selects the recovered window path"):
/// closing a window (either via Ctrl+W on its last tab or via window close on
/// a multi-tab window) and pressing Ctrl+Shift+T in another window reopens it
/// as a new window with its path selected in a focused address bar.
#[gpui_kit::test]
fn ctrl_shift_t_reopens_a_closed_window_with_address_selected(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    let beta = fx.root.join("beta");
    fs::write(alpha.join("alpha.txt"), "a").unwrap();

    // Case 1: close a single-tab child window with Ctrl+W -> Ctrl+Shift+T reopens a new window.
    let (child, child_ws) = two_windows(cx, &fx);
    navigate(cx, child, &child_ws, &alpha);
    cx.simulate_keystrokes(child, "ctrl-w");
    drop(child_ws);
    settle(cx, fx.handle);
    assert!(cx.update(|cx| ui::workspace_of(child, cx)).is_none());

    let before_tabs = fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len());
    keys(cx, fx.handle, "ctrl-shift-t");
    let (reopened, reopened_ws) = new_window(cx, &[fx.handle]);
    settle(cx, reopened);
    assert_eq!(
        fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        before_tabs,
        "reopened as a new window, not a tab in the opener"
    );
    let want = s(&alpha);
    assert_eq!(path_of(cx, &reopened_ws), want);
    assert_eq!(names_in(cx, &reopened_ws), ["alpha.txt"]);
    assert_eq!(
        address(cx, reopened, &reopened_ws),
        Some((want.clone(), 0..want.len(), true)),
        "recovered window selects its path in a focused address bar"
    );

    // Case 2: close a multi-tab window via native/titlebar window close -> Ctrl+Shift+T restores all tabs.
    press(cx, reopened, "escape");
    run(cx, reopened, CommandId::NewTab);
    navigate(cx, reopened, &reopened_ws, &beta);
    assert_eq!(
        reopened_ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        2
    );
    cx.update_window(reopened, |_, w, _| w.remove_window())
        .unwrap();
    drop(reopened_ws);
    settle(cx, fx.handle);

    keys(cx, fx.handle, "ctrl-shift-t");
    let (reopened2, reopened2_ws) = new_window(cx, &[fx.handle]);
    settle(cx, reopened2);
    assert_eq!(
        reopened2_ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        2,
        "multi-tab closed window restored both tabs"
    );
    let want_beta = s(&beta);
    assert_eq!(path_of(cx, &reopened2_ws), want_beta);
    assert_eq!(
        address(cx, reopened2, &reopened2_ws),
        Some((want_beta.clone(), 0..want_beta.len(), true))
    );
}

/// `window-tab-close-lifetime.spec.ts`: closing the active tab publishes the
/// remaining directory immediately (synchronously on click), and a rapid
/// Ctrl+Shift+T restores it without any delayed cleanup retiring the restored
/// tab.
#[gpui_kit::test]
fn closing_the_active_tab_publishes_remaining_directory_and_rapid_undo_survives(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    fs::write(alpha.join("inside.txt"), "x").unwrap();

    run(cx, fx.handle, CommandId::NewTab);
    navigate(cx, fx.handle, &fx.ws, &alpha);
    assert_eq!(fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()), 2);
    assert_eq!(names_in(cx, &fx.ws), ["inside.txt"]);

    // Click close on tab 1 and observe synchronous state publication before any timer advance.
    cx.update_window(fx.handle, |_, w, cx| w.click(("tab-close", 1usize), cx))
        .unwrap();
    assert_eq!(
        fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        1,
        "tab count updated synchronously"
    );
    assert_eq!(
        path_of(cx, &fx.ws),
        s(&fx.root),
        "remaining tab's directory published synchronously"
    );
    assert!(
        names_in(cx, &fx.ws).contains(&"notes.txt".to_string())
            && !names_in(cx, &fx.ws).contains(&"inside.txt".to_string()),
        "remaining directory entries visible immediately"
    );

    // Rapid Ctrl+Shift+T immediately restores the closed tab and survives later clock ticks.
    keys(cx, fx.handle, "ctrl-shift-t");
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx, fx.handle);
    assert_eq!(fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()), 2);
    assert_eq!(path_of(cx, &fx.ws), s(&alpha));
    assert_eq!(names_in(cx, &fx.ws), ["inside.txt"]);
}

/// `new-window-address-selection.spec.ts` ("the actual vertical/desktop tab
/// tear-off selects the moved path and preserves the other tab"): a tab
/// dragged past 36 px below the strip, or out of the window onto the
/// desktop, floats until released, then becomes a new window with its path
/// selected in a focused address bar.
#[cfg(not(target_os = "macos"))]
#[gpui_kit::test]
fn vertical_and_desktop_tab_tear_off_gestures_select_moved_path(cx: &mut TestAppContext) {
    use gpui_kit::{InputEvent as _, Modifiers, MouseDownEvent, MouseMoveEvent, MouseUpEvent};
    for gesture in ["vertical", "desktop"] {
        let fx = fixture(cx);
        let alpha = fx.root.join("alpha");
        fs::write(alpha.join("moved.txt"), "m").unwrap();
        run(cx, fx.handle, CommandId::NewTab);
        navigate(cx, fx.handle, &fx.ws, &alpha);
        assert_eq!(fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()), 2);

        let tab_pos = cx
            .update_window(fx.handle, |_, w, cx| {
                w.render_frame(cx);
                w.find(("tab", 1usize)).bounds().center()
            })
            .unwrap();
        let target = if gesture == "vertical" {
            // Clear of the pane's edges, which would take the tab (#2401).
            cx.update_window(fx.handle, |_, w, _| w.find("pane-column").bounds().center())
                .unwrap()
        } else {
            // Outside the 1000px-wide window horizontally onto the desktop.
            point(px(1400.), tab_pos.y)
        };
        let dispatch = |cx: &mut TestAppContext, ev: gpui_kit::PlatformInput| {
            cx.update_window(fx.handle, |_, w, cx| w.dispatch_event(ev, cx))
                .unwrap();
            settle(cx, fx.handle);
        };
        dispatch(
            cx,
            MouseMoveEvent {
                position: tab_pos,
                pressed_button: None,
                modifiers: Modifiers::default(),
            }
            .to_platform_input(),
        );
        dispatch(
            cx,
            MouseDownEvent {
                button: MouseButton::Left,
                position: tab_pos,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
        );
        for step in 1..=6 {
            let f = step as f32 / 6.0;
            let p = point(
                tab_pos.x + (target.x - tab_pos.x) * f,
                tab_pos.y + (target.y - tab_pos.y) * f,
            );
            dispatch(
                cx,
                MouseMoveEvent {
                    position: p,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::default(),
                }
                .to_platform_input(),
            );
        }
        // Pulled off its strip, the tab floats as a ghost: no window opens
        // until the release (Chrome; the maintainer's check 2026-12-20).
        assert_eq!(
            fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
            2,
            "{gesture}: the tab stays until released"
        );
        assert_eq!(
            cx.windows().len(),
            1,
            "{gesture}: no window opened mid-drag"
        );
        assert!(
            cx.update(|cx| cx.has_active_drag()),
            "{gesture}: the tab floats as a drag"
        );
        dispatch(
            cx,
            MouseUpEvent {
                button: MouseButton::Left,
                position: target,
                modifiers: Modifiers::default(),
                click_count: 1,
            }
            .to_platform_input(),
        );

        assert_eq!(
            fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
            1,
            "{gesture}: source window kept the other tab"
        );
        assert_eq!(path_of(cx, &fx.ws), s(&fx.root));

        let (child, child_ws) = new_window(cx, &[fx.handle]);
        settle(cx, child);
        let want = s(&alpha);
        assert_eq!(path_of(cx, &child_ws), want, "{gesture}: moved path");
        assert_eq!(names_in(cx, &child_ws), ["moved.txt"]);
        assert_eq!(
            address(cx, child, &child_ws),
            Some((want.clone(), 0..want.len(), true)),
            "{gesture}: torn-off window selected its moved path"
        );
        for h in [fx.handle, child] {
            let _ = cx.update_window(h, |_, w, _| w.remove_window());
        }
        drop((fx, child_ws));
        cx.run_until_parked();
    }
}

/// `window-transfer-lifetime.spec.ts` ("concurrent same-path children each
/// become functional and keep independent navigation").
#[gpui_kit::test]
fn concurrent_same_path_windows_stay_independent(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    let beta = fx.root.join("beta");
    fs::write(alpha.join("source.txt"), "s").unwrap();
    fs::write(beta.join("destination.txt"), "d").unwrap();
    navigate(cx, fx.handle, &fx.ws, &alpha);

    // Open two concurrent children pointing at the same source path.
    let opened = cx.update(|cx| {
        let mut out = Vec::new();
        for _ in 0..2 {
            out.push(
                ui::open_workspace_window(
                    ui::WindowRequest {
                        path: s(&alpha),
                        ..Default::default()
                    },
                    cx,
                )
                .unwrap(),
            );
        }
        out
    });
    assert_eq!(opened.len(), 2);
    assert_ne!(opened[0].0.window_id(), opened[1].0.window_id());
    for (h, ws) in &opened {
        settle(cx, *h);
        assert_eq!(names_in(cx, ws), ["source.txt"]);
    }

    // Navigate child 0 to beta; child 1 and main remain independently on alpha.
    navigate(cx, opened[0].0, &opened[0].1, &beta);
    assert_eq!(names_in(cx, &opened[0].1), ["destination.txt"]);
    assert_eq!(names_in(cx, &opened[1].1), ["source.txt"]);
    assert_eq!(names_in(cx, &fx.ws), ["source.txt"]);
}

/// `window-transfer-lifetime.spec.ts` ("a last-tab transfer closes its source
/// only after the other window adopts it" + live watcher after adoption, and
/// unrelated windows stay untouched; transferred last tab does not pollute
/// `closed_tabs`).
#[gpui_kit::test]
fn last_tab_transfer_closes_source_after_adoption_and_preserves_watchers(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    let beta = fx.root.join("beta");
    fs::write(alpha.join("source.txt"), "s").unwrap();
    fs::write(beta.join("destination.txt"), "d").unwrap();
    navigate(cx, fx.handle, &fx.ws, &alpha);

    let (source_h, source_ws) = two_windows(cx, &fx);
    navigate(cx, source_h, &source_ws, &beta);
    let (unrelated_h, unrelated_ws) = cx.update(|cx| {
        ui::open_workspace_window(
            ui::WindowRequest {
                path: s(&alpha),
                ..Default::default()
            },
            cx,
        )
        .unwrap()
    });
    settle(cx, unrelated_h);

    let main_tabs_before = fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len());
    let main_client = fx.ws.read_with(cx, |ws, _| ws.client_id());
    let moved = cx
        .update_window(source_h, |_, w, cx| {
            ui::transfer_tab(source_ws.clone(), 0, main_client, None, w, cx)
        })
        .unwrap();
    assert!(moved, "last-tab transfer succeeded");
    drop(source_ws);
    settle(cx, fx.handle);
    assert!(
        cx.update(|cx| ui::workspace_of(source_h, cx)).is_none(),
        "source window closed after target confirmed adoption"
    );
    assert_eq!(
        fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        main_tabs_before + 1
    );
    assert_eq!(path_of(cx, &fx.ws), s(&beta));
    assert_eq!(names_in(cx, &fx.ws), ["destination.txt"]);

    // Live watcher on the adopted tab's folder refreshes the destination.
    fs::write(beta.join("after-transfer.txt"), "native watcher").unwrap();
    fx.watcher.changed(&beta);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, fx.handle);
    assert!(names_in(cx, &fx.ws).contains(&"after-transfer.txt".to_string()));

    // Unrelated third window is untouched.
    assert_eq!(
        unrelated_ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        1
    );
    assert_eq!(names_in(cx, &unrelated_ws), ["source.txt"]);

    // Transferred last tab must NOT enter `closed_tabs`.
    assert!(
        cx.update(|cx| AppState::get(cx).closed_tabs.is_empty()),
        "transferred tab must not be pushed onto closed_tabs"
    );
}

/// `window-transfer-lifetime.spec.ts` ("tear-off adoption preserves a split tab
/// while leaving the original window usable" + "restores every pane and watcher
/// in a large transferred active layout" — 8 panes).
#[gpui_kit::test]
fn tear_off_preserves_split_and_eight_pane_layouts_and_watchers(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let dirs: Vec<PathBuf> = (0..8)
        .map(|i| {
            let d = fx.root.join(format!("large-pane-{i}"));
            fs::create_dir(&d).unwrap();
            fs::write(d.join(format!("pane-{i}.txt")), format!("pane {i}")).unwrap();
            d
        })
        .collect();

    // Open a new tab and build an 8-pane split layout, leaving pane 7 active.
    run(cx, fx.handle, CommandId::NewTab);
    navigate(cx, fx.handle, &fx.ws, &dirs[0]);
    for d in &dirs[1..] {
        run(cx, fx.handle, CommandId::SplitRight);
        navigate(cx, fx.handle, &fx.ws, d);
    }
    assert_eq!(
        fx.ws
            .read_with(cx, |ws, _| ws.workspace().active_tab().panes().len()),
        8
    );
    let tabs_before = fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len());

    // Tear off the 8-pane tab into a new window.
    let (torn_h, torn_ws) = cx
        .update_window(fx.handle, |_, w, cx| {
            ui::tear_off_tab(fx.ws.clone(), 1, None, w, cx)
        })
        .unwrap()
        .expect("tear-off opened a new window");
    settle(cx, fx.handle);
    settle(cx, torn_h);

    assert_eq!(
        fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        tabs_before - 1,
        "source stripped the transferred tab"
    );
    assert_eq!(path_of(cx, &fx.ws), s(&fx.root), "source stays usable");

    let panes = torn_ws.read_with(cx, |ws, _| ws.workspace().active_tab().panes());
    assert_eq!(panes.len(), 8, "all 8 split panes preserved");
    assert_eq!(
        path_of(cx, &torn_ws),
        s(&dirs[7]),
        "final pane remained active"
    );
    let mut all_entries = Vec::new();
    for id in &panes {
        let entries: Vec<String> = torn_ws.read_with(cx, |ws, cx| {
            let st = &ws.pane(*id).unwrap().read(cx).state;
            (0..st.len())
                .map(|i| explorer_gpui::domain::paths::basename(&st.path_at(i)).to_string())
                .collect()
        });
        all_entries.extend(entries);
    }
    for i in 0..8 {
        assert!(
            all_entries.contains(&format!("pane-{i}.txt")),
            "pane {i} listing restored"
        );
    }

    // Live watcher on pane 0 refreshes after transfer.
    fs::write(dirs[0].join("after-large-transfer.txt"), "watcher").unwrap();
    fx.watcher.changed(&dirs[0]);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, torn_h);
    let p0_entries: Vec<String> = torn_ws.read_with(cx, |ws, cx| {
        let st = &ws.pane(panes[0]).unwrap().read(cx).state;
        (0..st.len())
            .map(|i| explorer_gpui::domain::paths::basename(&st.path_at(i)).to_string())
            .collect()
    });
    assert!(
        p0_entries.contains(&"after-large-transfer.txt".to_string()),
        "watcher on non-active transferred pane remained live"
    );
}

/// Pointer drag of a tab outside the strip onto another visible window's
/// screen bounds transfers the tab via `window_at_screen_pos` + `transfer_tab`,
/// closing the source when it was its last tab.
#[cfg(not(target_os = "macos"))]
#[gpui_kit::test]
fn tab_drag_to_another_window_transfers_tab_and_closes_last_tab_source(cx: &mut TestAppContext) {
    use gpui_kit::{InputEvent as _, Modifiers, MouseDownEvent, MouseMoveEvent, MouseUpEvent};
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    fs::write(alpha.join("dragged.txt"), "d").unwrap();

    // Open a second window positioned to the right of fx (at x=1150, y=50).
    let (target_h, target_ws) = cx.update(|cx| {
        ui::open_workspace_window(
            ui::WindowRequest {
                path: s(&fx.root),
                origin: Some(point(px(1150.), px(50.))),
                ..Default::default()
            },
            cx,
        )
        .unwrap()
    });
    settle(cx, target_h);

    // Open a single-tab source window at (100, 50) -> navigate to alpha.
    navigate(cx, fx.handle, &fx.ws, &alpha);
    let tab_pos = cx
        .update_window(fx.handle, |_, w, cx| {
            w.render_frame(cx);
            w.find(("tab", 0usize)).bounds().center()
        })
        .unwrap();
    // Window fx has origin (100, 50), so local x = 1200 => screen x = 1300 (inside target_h at 1150..2350).
    let over_target = point(px(1200.), tab_pos.y);
    let dispatch = |cx: &mut TestAppContext, ev: gpui_kit::PlatformInput| {
        cx.update_window(fx.handle, |_, w, cx| w.dispatch_event(ev, cx))
            .unwrap();
    };
    dispatch(
        cx,
        MouseDownEvent {
            button: MouseButton::Left,
            position: tab_pos,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    dispatch(
        cx,
        MouseMoveEvent {
            position: over_target,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }
        .to_platform_input(),
    );
    dispatch(
        cx,
        MouseUpEvent {
            button: MouseButton::Left,
            position: over_target,
            modifiers: Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input(),
    );
    drop(fx.ws);
    settle(cx, target_h);

    assert!(
        cx.update(|cx| ui::workspace_of(fx.handle, cx)).is_none(),
        "last-tab source window closed after cross-window tab drop"
    );
    assert_eq!(
        target_ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        2,
        "target adopted the dropped tab"
    );
    assert_eq!(path_of(cx, &target_ws), s(&alpha));
    assert_eq!(names_in(cx, &target_ws), ["dragged.txt"]);
}

/// `WindowTabBar.svelte` drop rule ("released over our own window, but not
/// the tab strip: no-op"): a tab dragged sideways and released a little
/// below its own strip (under the 36 px tear-off distance) stays in its
/// window, even where an overlapping Ctrl+N child, cascaded 30 px down and
/// right, also covers the release point.
#[gpui_kit::test]
fn a_tab_released_just_below_its_strip_stays_even_over_an_overlapping_window(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{InputEvent as _, Modifiers, MouseDownEvent, MouseMoveEvent, MouseUpEvent};
    let fx = fixture(cx);
    run(cx, fx.handle, CommandId::NewTab);
    navigate(cx, fx.handle, &fx.ws, &fx.root.join("alpha"));
    let (child, child_ws) = two_windows(cx, &fx);
    assert_eq!(
        bounds_of(cx, child).origin,
        point(px(130.), px(80.)),
        "the child overlaps the opener"
    );

    let (tab_pos, tab_bounds) = cx
        .update_window(fx.handle, |_, w, cx| {
            w.render_frame(cx);
            let b = w.find(("tab", 1usize)).bounds();
            (b.center(), b)
        })
        .unwrap();
    let sideways = point(tab_pos.x - px(40.), tab_pos.y);
    let below = point(sideways.x, tab_pos.y + px(30.));
    assert!(below.y > tab_bounds.bottom(), "released outside the strip");
    let dispatch = |cx: &mut TestAppContext, ev: gpui_kit::PlatformInput| {
        cx.update_window(fx.handle, |_, w, cx| w.dispatch_event(ev, cx))
            .unwrap();
        settle(cx, fx.handle);
    };
    dispatch(
        cx,
        MouseDownEvent {
            button: MouseButton::Left,
            position: tab_pos,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    for position in [sideways, below] {
        dispatch(
            cx,
            MouseMoveEvent {
                position,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::default(),
            }
            .to_platform_input(),
        );
    }
    dispatch(
        cx,
        MouseUpEvent {
            button: MouseButton::Left,
            position: below,
            modifiers: Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input(),
    );
    settle(cx, child);

    assert_eq!(
        fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        2,
        "the dragged tab stayed in its own window"
    );
    assert_eq!(
        child_ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        1,
        "the overlapping window adopted nothing"
    );
    assert_eq!(path_of(cx, &child_ws), s(&fx.root.join("beta")));
    assert_eq!(cx.windows().len(), 2, "nothing was torn off");
}

/// The repository root whose commit graph the active pane of `ws` shows.
fn graph_root(cx: &mut TestAppContext, ws: &Entity<WorkspaceView>) -> Option<String> {
    ws.read_with(cx, |ws, cx| {
        ws.active_pane()
            .read(cx)
            .graph()
            .map(|g| g.read(cx).root().to_string())
    })
}

/// `persistTab` keeps a pane's `gitGraph` (#272), so a tab showing the
/// commit graph still shows it after a tear-off into a new window and after
/// Ctrl+W then Ctrl+Shift+T.
#[gpui_kit::test]
fn a_tab_showing_the_commit_graph_keeps_it_through_tear_off_and_reopen(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |st| st.settings.enable_git_graph = true);
    git(&fx.root, &["init", "-q", "-b", "main"]);
    git(&fx.root, &["add", "."]);
    git(
        &fx.root,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "c",
        ],
    );
    run(cx, fx.handle, CommandId::NewTab);
    run(cx, fx.handle, CommandId::GitShowGraph);
    let repo = common::slashed(&fx.root);
    assert_eq!(graph_root(cx, &fx.ws), Some(repo.clone()), "graph shown");

    let source = fx.ws.clone();
    let torn = cx
        .update_window(fx.handle, |_, w, cx| {
            ui::tear_off_tab(source, 1, None, w, cx).map(|(h, _)| h)
        })
        .unwrap()
        .expect("tore off");
    settle(cx, torn);
    let torn_ws = cx.update(|cx| ui::workspace_of(torn, cx)).unwrap();
    assert_eq!(
        graph_root(cx, &torn_ws),
        Some(repo.clone()),
        "the torn-off tab still shows the graph"
    );
    assert_eq!(
        graph_root(cx, &fx.ws),
        None,
        "the source's other tab lists files"
    );

    assert_eq!(
        address(cx, torn, &torn_ws),
        None,
        "no hidden address field takes the keys (the graph replaces the bar)"
    );
    keys(cx, torn, "ctrl-t");
    run(cx, torn, CommandId::PrevTab);
    assert_eq!(
        torn_ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        2
    );
    assert_eq!(graph_root(cx, &torn_ws), Some(repo.clone()));
    run(cx, torn, CommandId::CloseTab);
    assert_eq!(graph_root(cx, &torn_ws), None);
    keys(cx, torn, "ctrl-shift-t");
    assert_eq!(
        graph_root(cx, &torn_ws),
        Some(repo),
        "the reopened tab shows the graph again"
    );
}

/// W-R4: a pane whose commit graph is hidden because the Git Commit Graph
/// flag is off keeps the graph's repository in its saved leaf, whether the
/// graph was restored from the session while the flag was off or the flag
/// went off while it was shown, and the graph comes back once the flag is
/// on again. It used to be dropped from the session.
#[gpui_kit::test]
fn a_graph_hidden_while_its_flag_is_off_is_kept_and_comes_back(cx: &mut TestAppContext) {
    use explorer_gpui::domain::window_session::{SavedLeaf, SavedNode, SavedTab, SavedWindow};
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::write(root.join("a.txt"), "a").unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "."]);
    git(
        &root,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "c",
        ],
    );
    let repo = s(&root);
    cx.executor().allow_parking();
    let opened = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.settings.new_tab_home = false;
        state.blocking = BlockingPool::Executor;
        state.home = repo.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        state.settings.enable_git_graph = false;
        state.store.session = vec![SavedWindow {
            tabs: vec![SavedTab {
                layout: SavedNode::Leaf(SavedLeaf {
                    path: repo.clone(),
                    view: None,
                    git_graph: Some(repo.clone()),
                    file_view: None,
                    address_bar: None,
                    home: false,
                }),
                active_leaf: 0,
                name: None,
            }],
            active_tab: 0,
            frame: None,
        }];
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        ui::open_session_windows(None, cx)
    });
    let (handle, ws) = opened.into_iter().next().unwrap();
    settle(cx, handle);
    let saved_graph = |cx: &mut TestAppContext| {
        ws.read_with(cx, |ws, cx| match ws.capture_tab(0, cx).unwrap().0.layout {
            SavedNode::Leaf(leaf) => leaf.git_graph,
            other => panic!("{other:?}"),
        })
    };
    assert_eq!(graph_root(cx, &ws), None, "hidden while the flag is off");
    assert_eq!(
        saved_graph(cx),
        Some(repo.clone()),
        "the saved leaf keeps the hidden graph"
    );
    let flag = |cx: &mut TestAppContext, on: bool| {
        cx.update(|cx| AppState::update_settings(cx, |s| s.enable_git_graph = on));
        settle(cx, handle);
    };
    flag(cx, true);
    assert_eq!(
        graph_root(cx, &ws),
        Some(repo.clone()),
        "the graph comes back with its flag"
    );
    flag(cx, false);
    assert_eq!(graph_root(cx, &ws), None, "the flag hides it again");
    assert_eq!(saved_graph(cx), Some(repo.clone()), "and keeps it saved");
    flag(cx, true);
    assert_eq!(graph_root(cx, &ws), Some(repo));
}

/// `window-transfer-rejection.spec.ts`: rejected transfers (missing, destroyed,
/// hidden, non-explorer picker, unready destination, closing destination, self
/// transfer) retain the source tab with its split layout and live watchers
/// untouched, and never disturb surviving targets.
#[gpui_kit::test]
fn rejected_tab_transfers_retain_source_and_leave_targets_untouched(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    let beta = fx.root.join("beta");
    let warm = fx.root.join("warm");
    fs::create_dir(&warm).unwrap();
    fs::write(alpha.join("left.txt"), "l").unwrap();
    fs::write(beta.join("right.txt"), "r").unwrap();
    fs::write(warm.join("warm.txt"), "w").unwrap();

    // Build a 2-pane split tab in source (alpha | beta, beta active).
    navigate(cx, fx.handle, &fx.ws, &alpha);
    run(cx, fx.handle, CommandId::SplitRight);
    navigate(cx, fx.handle, &fx.ws, &beta);
    let source_tab_id = fx.ws.read_with(cx, |ws, _| ws.workspace().active_tab().id);
    let source_client = fx.ws.read_with(cx, |ws, _| ws.client_id());

    let verify_source_owns = |cx: &mut TestAppContext, marker: &str| {
        assert_eq!(
            fx.ws.read_with(cx, |ws, _| ws.workspace().active_tab().id),
            source_tab_id,
            "{marker}: source tab id unchanged"
        );
        assert_eq!(
            fx.ws
                .read_with(cx, |ws, _| ws.workspace().active_tab().panes().len()),
            2,
            "{marker}: split layout intact"
        );
        assert_eq!(path_of(cx, &fx.ws), s(&beta));
        fs::write(beta.join(marker), marker).unwrap();
        fx.watcher.changed(&beta);
        cx.executor().advance_clock(Duration::from_secs(2));
        settle(cx, fx.handle);
        assert!(
            names_in(cx, &fx.ws).contains(&marker.to_string()),
            "{marker}: source watcher remained live"
        );
    };

    // 1. Missing target & self-transfer.
    let moved_missing = cx
        .update_window(fx.handle, |_, w, cx| {
            ui::transfer_tab(fx.ws.clone(), 0, 999_999, None, w, cx)
        })
        .unwrap();
    assert!(!moved_missing);
    let moved_self = cx
        .update_window(fx.handle, |_, w, cx| {
            ui::transfer_tab(fx.ws.clone(), 0, source_client, None, w, cx)
        })
        .unwrap();
    assert!(!moved_self);
    verify_source_owns(cx, "after-missing.txt");

    // 2. Destroyed target.
    let (destroyed_h, destroyed_ws) = cx.update(|cx| {
        ui::open_workspace_window(
            ui::WindowRequest {
                path: s(&warm),
                ..Default::default()
            },
            cx,
        )
        .unwrap()
    });
    settle(cx, destroyed_h);
    let destroyed_id = destroyed_ws.read_with(cx, |ws, _| ws.client_id());
    cx.update_window(destroyed_h, |_, w, _| w.remove_window())
        .unwrap();
    drop(destroyed_ws);
    settle(cx, fx.handle);
    let moved_destroyed = cx
        .update_window(fx.handle, |_, w, cx| {
            ui::transfer_tab(fx.ws.clone(), 0, destroyed_id, None, w, cx)
        })
        .unwrap();
    assert!(!moved_destroyed);
    verify_source_owns(cx, "after-destroyed.txt");

    // 3. Hidden target (e.g. parked window): rejected and untouched.
    let (hidden_h, hidden_ws) = cx.update(|cx| {
        ui::open_workspace_window(
            ui::WindowRequest {
                path: s(&warm),
                ..Default::default()
            },
            cx,
        )
        .unwrap()
    });
    settle(cx, hidden_h);
    let hidden_id = hidden_ws.read_with(cx, |ws, _| ws.client_id());
    cx.update(|cx| AppState::set_window_transfer_state(hidden_id, false, true, cx));
    let moved_hidden = cx
        .update_window(fx.handle, |_, w, cx| {
            ui::transfer_tab(fx.ws.clone(), 0, hidden_id, None, w, cx)
        })
        .unwrap();
    assert!(!moved_hidden);
    assert_eq!(
        hidden_ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        1,
        "hidden target did not adopt"
    );
    verify_source_owns(cx, "after-hidden.txt");

    // 4. Non-explorer (picker) target: visible to hit-test, rejects transfer.
    let picker_h = cx.update(|cx| {
        let h = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(1400.), px(50.)),
                    size: size(px(500.), px(400.)),
                })),
                ..Default::default()
            },
            cx,
            |_, cx| cx.new(|_| gpui_kit::Empty),
        )
        .unwrap()
        .0;
        AppState::register_non_explorer_window(h.window_id().as_u64(), h, true, cx);
        h
    });
    let picker_id = picker_h.window_id().as_u64();
    assert_eq!(
        cx.update(|cx| AppState::window_at_screen_pos(1500.0, 100.0, None, cx)),
        Some(picker_id),
        "visible picker still intercepts screen hit-test so drops reject instead of tearing off"
    );
    let moved_picker = cx
        .update_window(fx.handle, |_, w, cx| {
            ui::transfer_tab(fx.ws.clone(), 0, picker_id, None, w, cx)
        })
        .unwrap();
    assert!(!moved_picker);
    verify_source_owns(cx, "after-picker.txt");

    // 5. Unready destination (`accepts_transfers = false`): rejected and untouched.
    let (unready_h, unready_ws) = cx.update(|cx| {
        ui::open_workspace_window(
            ui::WindowRequest {
                path: s(&warm),
                ..Default::default()
            },
            cx,
        )
        .unwrap()
    });
    settle(cx, unready_h);
    let unready_id = unready_ws.read_with(cx, |ws, _| ws.client_id());
    cx.update(|cx| AppState::set_window_transfer_state(unready_id, true, false, cx));
    let moved_unready = cx
        .update_window(fx.handle, |_, w, cx| {
            ui::transfer_tab(fx.ws.clone(), 0, unready_id, None, w, cx)
        })
        .unwrap();
    assert!(!moved_unready);
    assert_eq!(
        unready_ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        1
    );
    assert_eq!(path_of(cx, &unready_ws), s(&warm));
    verify_source_owns(cx, "after-unready.txt");

    // 6. Destination already closing (close requested, window not yet
    // gone): rejected, source retains the tab, destination closes.
    let (closing_h, closing_ws) = cx.update(|cx| {
        ui::open_workspace_window(
            ui::WindowRequest {
                path: s(&warm),
                ..Default::default()
            },
            cx,
        )
        .unwrap()
    });
    settle(cx, closing_h);
    let closing_id = closing_ws.read_with(cx, |ws, _| ws.client_id());
    cx.update(|cx| AppState::mark_window_closing(closing_id, cx));
    let moved_closing = cx
        .update_window(fx.handle, |_, w, cx| {
            ui::transfer_tab(fx.ws.clone(), 0, closing_id, None, w, cx)
        })
        .unwrap();
    assert!(
        !moved_closing,
        "a closing destination must reject the transfer"
    );
    cx.update_window(closing_h, |_, w, _| w.remove_window())
        .unwrap();
    drop(closing_ws);
    settle(cx, fx.handle);
    assert!(cx.update(|cx| ui::workspace_of(closing_h, cx)).is_none());
    verify_source_owns(cx, "after-receipt-close.txt");
}

/// `window-transfer-lifetime.spec.ts` ("titlebar close retires only its
/// requested window" + "native close retires only its requested window").
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn titlebar_and_native_close_retire_only_the_requested_window(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    let beta = fx.root.join("beta");
    fs::write(alpha.join("source.txt"), "s").unwrap();
    fs::write(beta.join("dest.txt"), "d").unwrap();
    navigate(cx, fx.handle, &fx.ws, &alpha);

    let (c1, ws1) = two_windows(cx, &fx);
    let (c2, ws2) = cx.update(|cx| {
        ui::open_workspace_window(
            ui::WindowRequest {
                path: s(&beta),
                ..Default::default()
            },
            cx,
        )
        .unwrap()
    });
    settle(cx, c2);

    // 1. Titlebar Close button retires only c1.
    cx.update_window(c1, |_, w, cx| {
        w.render_frame(cx);
        w.click("window-close", cx);
    })
    .unwrap();
    drop(ws1);
    settle(cx, fx.handle);
    assert!(cx.update(|cx| ui::workspace_of(c1, cx)).is_none());
    assert!(cx.update(|cx| ui::workspace_of(c2, cx)).is_some());
    fs::write(alpha.join("survived-titlebar.txt"), "ok").unwrap();
    fx.watcher.changed(&alpha);
    cx.executor().advance_clock(Duration::from_secs(2));
    settle(cx, fx.handle);
    assert!(names_in(cx, &fx.ws).contains(&"survived-titlebar.txt".to_string()));

    // 2. Native close retires only c2.
    cx.update_window(c2, |_, w, _| w.remove_window()).unwrap();
    drop(ws2);
    settle(cx, fx.handle);
    assert!(cx.update(|cx| ui::workspace_of(c2, cx)).is_none());
    fs::write(alpha.join("survived-native.txt"), "ok").unwrap();
    fx.watcher.changed(&alpha);
    cx.executor().advance_clock(Duration::from_secs(2));
    settle(cx, fx.handle);
    assert!(names_in(cx, &fx.ws).contains(&"survived-native.txt".to_string()));
    navigate(cx, fx.handle, &fx.ws, &beta);
    assert_eq!(names_in(cx, &fx.ws), ["dest.txt"]);
}

fn wait_signal(
    cx: &mut TestAppContext,
    rx: &mut futures::channel::oneshot::Receiver<()>,
    label: &str,
) {
    for _ in 0..200 {
        cx.run_until_parked();
        if let Ok(Some(())) = rx.try_recv() {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("signal {label} never fired");
}

fn select_entry(cx: &mut TestAppContext, handle: AnyWindowHandle, path: &Path) {
    let id = format!("entry-{}", s(path));
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click(id, cx);
    })
    .unwrap();
    settle(cx, handle);
}

/// `clipboard-cross-window.spec.ts` ("both windows receive B and paste B from
/// the native clipboard") + `C:0687569f4`: overlapping Copies from two windows
/// serialize in FIFO queue order even when B's gate releases first; both
/// windows observe B and paste only B into their respective folders.
#[gpui_kit::test]
fn cross_window_overlapping_copy_publishes_latest_to_both_windows(cx: &mut TestAppContext) {
    let clip = explorer_gpui::model::clipboard::Memory::default();
    let clip_for_state = clip.clone();
    let fx = fixture_with(cx, move |state| {
        state.os_clipboard = Rc::new(clip_for_state);
    });
    let work = fx.root.join("clip-copy");
    fs::create_dir(&work).unwrap();
    let older = work.join("older.txt");
    let latest = work.join("latest.txt");
    let dest_a = fx.root.join("paste-in-A");
    let dest_b = fx.root.join("paste-in-B");
    fs::write(&older, "older payload\n").unwrap();
    fs::write(&latest, "latest payload\n").unwrap();
    fs::create_dir(&dest_a).unwrap();
    fs::create_dir(&dest_b).unwrap();
    navigate(cx, fx.handle, &fx.ws, &work);
    let (child, child_ws) = two_windows(cx, &fx);
    navigate(cx, child, &child_ws, &work);

    let (mut older_started, older_release) = clip.hold_publish(&s(&older));
    let (mut latest_started, latest_release) = clip.hold_publish(&s(&latest));

    // Window A starts Copy(older.txt) -> reaches head of FIFO queue.
    select_entry(cx, fx.handle, &older);
    cx.simulate_keystrokes(fx.handle, "ctrl-c");
    wait_signal(cx, &mut older_started, "older started");

    // Window B starts Copy(latest.txt) -> queued behind A.
    select_entry(cx, child, &latest);
    cx.simulate_keystrokes(child, "ctrl-c");
    cx.run_until_parked();

    // Release B's gate FIRST: FIFO queue must still hold B behind A.
    let _ = latest_release.send(());
    cx.run_until_parked();
    assert!(
        latest_started.try_recv().unwrap().is_none(),
        "FIFO queue keeps B behind held A even when B's gate releases first"
    );

    // Release A -> A finishes, then B runs and wins as latest.
    let _ = older_release.send(());
    wait_signal(cx, &mut latest_started, "latest started after older");
    settle(cx, fx.handle);
    settle(cx, child);

    assert_eq!(clip.os_paths(), vec![s(&latest)]);
    let content = cx.update(|cx| AppState::get(cx).clipboard.content().cloned());
    assert_eq!(
        content,
        Some(explorer_gpui::domain::clipboard::Content {
            paths: vec![s(&latest)],
            op: explorer_gpui::domain::clipboard::Op::Copy,
        })
    );

    // Both windows paste only latest.txt.
    for (h, ws, dest) in [(fx.handle, &fx.ws, &dest_a), (child, &child_ws, &dest_b)] {
        navigate(cx, h, ws, dest);
        keys(cx, h, "ctrl-v");
        assert_eq!(
            fs::read_to_string(dest.join("latest.txt")).unwrap(),
            "latest payload\n"
        );
        assert!(!dest.join("older.txt").exists());
        assert!(names_in(cx, ws).contains(&"latest.txt".to_string()));
    }
    assert!(older.is_file() && latest.is_file());
}

/// `clipboard-cross-window.spec.ts` ("the latest Cut moves only B; an external
/// Copy subsequently wins") + `C:0687569f4`.
#[gpui_kit::test]
fn cross_window_cut_moves_only_latest_and_external_copy_wins(cx: &mut TestAppContext) {
    let clip = explorer_gpui::model::clipboard::Memory::default();
    let clip_for_state = clip.clone();
    let fx = fixture_with(cx, move |state| {
        state.os_clipboard = Rc::new(clip_for_state);
    });
    let work = fx.root.join("clip-cut");
    fs::create_dir(&work).unwrap();
    let older = work.join("older.txt");
    let latest = work.join("latest.txt");
    let external = work.join("external.txt");
    let moved = fx.root.join("moved");
    fs::write(&older, "older payload\n").unwrap();
    fs::write(&latest, "latest payload\n").unwrap();
    fs::write(&external, "external payload\n").unwrap();
    fs::create_dir(&moved).unwrap();
    navigate(cx, fx.handle, &fx.ws, &work);
    let (child, child_ws) = two_windows(cx, &fx);
    navigate(cx, child, &child_ws, &work);

    let (mut older_started, older_release) = clip.hold_publish(&s(&older));
    let (mut latest_started, latest_release) = clip.hold_publish(&s(&latest));

    select_entry(cx, fx.handle, &older);
    cx.simulate_keystrokes(fx.handle, "ctrl-x");
    wait_signal(cx, &mut older_started, "older cut started");

    select_entry(cx, child, &latest);
    cx.simulate_keystrokes(child, "ctrl-x");
    cx.run_until_parked();

    let _ = older_release.send(());
    wait_signal(cx, &mut latest_started, "latest cut started");
    let _ = latest_release.send(());
    settle(cx, fx.handle);
    settle(cx, child);

    assert_eq!(clip.os_paths(), vec![s(&latest)]);
    assert_eq!(
        cx.update(|cx| AppState::get(cx).clipboard.content().cloned()),
        Some(explorer_gpui::domain::clipboard::Content {
            paths: vec![s(&latest)],
            op: explorer_gpui::domain::clipboard::Op::Cut,
        })
    );

    // Pasting in main moves only latest.txt, leaving older.txt intact.
    navigate(cx, fx.handle, &fx.ws, &moved);
    keys(cx, fx.handle, "ctrl-v");
    assert_eq!(
        fs::read_to_string(moved.join("latest.txt")).unwrap(),
        "latest payload\n"
    );
    assert!(!latest.exists(), "latest was moved");
    assert!(older.is_file(), "older stayed put");
    assert!(names_in(cx, &fx.ws).contains(&"latest.txt".to_string()));

    // An external Copy subsequently wins and pastes as Copy.
    clip.replace_externally(vec![s(&external)]);
    keys(cx, fx.handle, "ctrl-v");
    assert_eq!(
        fs::read_to_string(moved.join("external.txt")).unwrap(),
        "external payload\n"
    );
    assert!(external.is_file(), "external copy leaves source intact");
}

/// `clipboard-cross-window.spec.ts` ("publishes a settled Copy even when its
/// originating window closes") + `C:0687569f4`.
#[gpui_kit::test]
fn settled_copy_publishes_after_originating_window_closes(cx: &mut TestAppContext) {
    let clip = explorer_gpui::model::clipboard::Memory::default();
    let clip_for_state = clip.clone();
    let fx = fixture_with(cx, move |state| {
        state.os_clipboard = Rc::new(clip_for_state);
    });
    let work = fx.root.join("clip-close");
    fs::create_dir(&work).unwrap();
    let older = work.join("older.txt");
    let external = work.join("external.txt");
    fs::write(&older, "older payload\n").unwrap();
    fs::write(&external, "external payload\n").unwrap();
    navigate(cx, fx.handle, &fx.ws, &work);
    let (child, child_ws) = two_windows(cx, &fx);
    navigate(cx, child, &child_ws, &work);

    select_entry(cx, fx.handle, &external);
    keys(cx, fx.handle, "ctrl-c");
    assert_eq!(clip.os_paths(), vec![s(&external)]);

    // Child starts Copy(older.txt), then closes BEFORE its publish finishes.
    let (mut older_started, older_release) = clip.hold_publish(&s(&older));
    select_entry(cx, child, &older);
    cx.simulate_keystrokes(child, "ctrl-c");
    wait_signal(cx, &mut older_started, "child copy started");

    cx.update_window(child, |_, w, _| w.remove_window())
        .unwrap();
    drop(child_ws);
    cx.run_until_parked();
    assert!(cx.update(|cx| ui::workspace_of(child, cx)).is_none());

    // Releasing the gate publishes to the OS clipboard and updates AppState::clipboard
    // without needing a paste or manual snapshot in the surviving window.
    let _ = older_release.send(());
    settle(cx, fx.handle);
    assert_eq!(clip.os_paths(), vec![s(&older)]);
    assert_eq!(
        cx.update(|cx| AppState::get(cx).clipboard.content().cloned()),
        Some(explorer_gpui::domain::clipboard::Content {
            paths: vec![s(&older)],
            op: explorer_gpui::domain::clipboard::Op::Copy,
        })
    );
}

/// `e2e/new-window-address-bar-focus.spec.ts` ("{mode}: {action} tab keeps
/// keyboard browsing after new-window address selection"): across Details,
/// List and Tiles, after Escape closes the initial new-window address edit,
/// opening a tab and switching by click or Ctrl+Shift+Tab keeps keyboard
/// browsing (type-ahead, Enter, Ctrl+L) without re-opening the address bar.
#[cfg(not(target_os = "macos"))]
#[gpui_kit::test]
fn tab_open_and_switch_keep_keyboard_browsing_after_new_window_address_selection(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let docs = root.join("Documents");
    let project = docs.join("project");
    fs::create_dir_all(&project).unwrap();
    fs::write(root.join("readme.txt"), "hi").unwrap();

    for mode in [ViewMode::Details, ViewMode::List, ViewMode::Tiles] {
        for action in ["open", "switch-click", "switch-shortcut"] {
            cx.executor().allow_parking();
            let (handle, ws) = cx.update(|cx| {
                let mut state = AppState::new(None);
                state.settings.new_tab_home = false;
                state.blocking = BlockingPool::Executor;
                state.home = s(&root);
                state.watcher = Rc::new(ManualWatcher::default());
                state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
                state.settings.set_view_mode(mode);
                ui::init(state, cx);
                cx.set_reduce_motion(true);
                ui::open_workspace_window(
                    ui::WindowRequest {
                        path: s(&root),
                        view: Some(mode),
                        focus_address: true,
                        ..Default::default()
                    },
                    cx,
                )
                .unwrap()
            });
            settle(cx, handle);

            let want = s(&root);
            assert_eq!(
                address(cx, handle, &ws),
                Some((want.clone(), 0..want.len(), true)),
                "{mode:?}/{action}: new window focused address bar"
            );
            press(cx, handle, "escape");
            assert_eq!(address(cx, handle, &ws), None);

            keys(cx, handle, "ctrl-t");
            assert_eq!(ws.read_with(cx, |ws, _| ws.workspace().tabs().len()), 2);
            match action {
                "switch-click" => {
                    cx.update_window(handle, |_, w, cx| {
                        w.render_frame(cx);
                        w.click(("tab", 0usize), cx);
                    })
                    .unwrap();
                    settle(cx, handle);
                }
                "switch-shortcut" => {
                    keys(cx, handle, "ctrl-shift-tab");
                }
                _ => {}
            }
            assert_eq!(
                address(cx, handle, &ws),
                None,
                "{mode:?}/{action}: address bar stayed closed"
            );

            // Type-ahead selects Documents without opening address bar, then Enter enters it.
            cx.update_window(handle, |_, w, cx| w.input("Doc", cx))
                .unwrap();
            settle(cx, handle);
            assert_eq!(address(cx, handle, &ws), None);
            let selected = ws.read_with(cx, |ws, cx| {
                let st = &ws.active_pane().read(cx).state;
                st.cursor()
                    .map(|i| explorer_gpui::domain::paths::basename(&st.path_at(i)).to_string())
            });
            assert_eq!(
                selected.as_deref(),
                Some("Documents"),
                "{mode:?}/{action}: type-ahead selected Documents"
            );
            press(cx, handle, "enter");
            assert_eq!(path_of(cx, &ws), s(&docs));
            assert!(names_in(cx, &ws).contains(&"project".to_string()));

            // Ctrl+L still opens the focused address bar with the new path.
            keys(cx, handle, "ctrl-l");
            let docs_wire = s(&docs);
            assert_eq!(
                address(cx, handle, &ws),
                Some((docs_wire.clone(), 0..docs_wire.len(), true)),
                "{mode:?}/{action}: Ctrl+L opened address bar"
            );

            let _ = cx.update_window(handle, |_, w, _| w.remove_window());
            drop(ws);
            cx.run_until_parked();
        }
    }
}

/// `e2e/new-window-address-bar-focus.spec.ts` ("opening a tab during slow
/// window startup cancels pending address selection").
#[gpui_kit::test]
fn opening_a_tab_during_slow_new_window_startup_cancels_address_selection(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| cx.global_mut::<AppState>().listing_latency = Duration::from_secs(2));
    keys(cx, fx.handle, "ctrl-n");
    let (child, child_ws) = new_window(cx, &[fx.handle]);
    cx.run_until_parked();
    assert!(
        address(cx, child, &child_ws).is_some(),
        "new window starts with address bar focused"
    );

    // Open a new tab BEFORE the initial slow listing finishes.
    cx.simulate_keystrokes(child, "ctrl-t");
    cx.run_until_parked();
    assert_eq!(
        child_ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        2
    );
    assert_eq!(
        address(cx, child, &child_ws),
        None,
        "opening a tab cancels address edit immediately"
    );

    // When the slow initial listings arrive, the address bar stays closed.
    cx.executor().advance_clock(Duration::from_secs(3));
    settle(cx, child);
    assert_eq!(
        address(cx, child, &child_ws),
        None,
        "late initial listing does not re-open address bar"
    );
    keys(cx, child, "ctrl-l");
    assert!(
        address(cx, child, &child_ws).is_some_and(|(_, _, f)| f),
        "Ctrl+L still focuses the address bar afterwards"
    );
}

/// `e2e/new-window-address-bar-focus.spec.ts` ("new-window address selection
/// survives a settings remount during initial navigation").
#[gpui_kit::test]
fn new_window_address_selection_survives_settings_change_during_slow_load(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    fs::write(alpha.join("photo.jpg"), "img").unwrap();
    cx.update(|cx| {
        let st = cx.global_mut::<AppState>();
        st.settings.show_preview_pane = true;
        st.settings.preview_pane_position = "right".into();
        st.listing_latency = Duration::from_secs(2);
    });
    keys(cx, fx.handle, "ctrl-n");
    let (child, child_ws) = new_window(cx, &[fx.handle]);
    cx.run_until_parked();

    // Change preview dock position mid-initial-load (triggers settings_changed / layout update).
    cx.update(|cx| {
        AppState::update_settings(cx, |s| {
            s.preview_pane_position = "bottom".into();
        });
    });
    cx.executor().advance_clock(Duration::from_secs(3));
    settle(cx, child);

    let want = s(&fx.root);
    assert_eq!(
        address(cx, child, &child_ws),
        Some((want.clone(), 0..want.len(), true)),
        "address bar kept focus and full selection across settings change"
    );
    let dest = s(&alpha);
    cx.update_window(child, |_, w, cx| w.input(&dest, cx))
        .unwrap();
    press(cx, child, "enter");
    cx.executor().advance_clock(Duration::from_secs(3));
    settle(cx, child);
    assert_eq!(path_of(cx, &child_ws), dest);
    assert!(names_in(cx, &child_ws).contains(&"photo.jpg".to_string()));
}

/// `A:182`: window lifecycle decisions use live registry state, never a
/// hardcoded "main" label — closing the original first window leaves any child
/// window alive, navigable, watched, and able to open new windows of its own.
#[gpui_kit::test]
fn closing_the_original_window_keeps_the_child_window_alive_and_functional(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    let beta = fx.root.join("beta");
    fs::write(alpha.join("a.txt"), "a").unwrap();
    fs::write(beta.join("b.txt"), "b").unwrap();

    let (child, child_ws) = two_windows(cx, &fx);
    let main_id = fx.ws.read_with(cx, |ws, _| ws.client_id());
    let child_id = child_ws.read_with(cx, |ws, _| ws.client_id());

    // Close the original window first.
    cx.update_window(fx.handle, |_, w, _| w.remove_window())
        .unwrap();
    drop(fx.ws);
    settle(cx, child);
    assert!(cx.update(|cx| ui::workspace_of(fx.handle, cx)).is_none());
    assert!(cx.update(|cx| !AppState::has_window(main_id, cx)));
    assert!(cx.update(|cx| AppState::has_window(child_id, cx)));

    // Child remains fully functional: navigates, watches, and opens its own child.
    navigate(cx, child, &child_ws, &alpha);
    assert_eq!(names_in(cx, &child_ws), ["a.txt"]);
    fs::write(alpha.join("after-main-closed.txt"), "ok").unwrap();
    fx.watcher.changed(&alpha);
    cx.executor().advance_clock(Duration::from_secs(2));
    settle(cx, child);
    assert!(names_in(cx, &child_ws).contains(&"after-main-closed.txt".to_string()));

    keys(cx, child, "ctrl-n");
    let (grandchild, grandchild_ws) = new_window(cx, &[child]);
    settle(cx, grandchild);
    assert_eq!(path_of(cx, &grandchild_ws), s(&alpha));
    press(cx, grandchild, "escape");
    navigate(cx, grandchild, &grandchild_ws, &beta);
    assert_eq!(names_in(cx, &grandchild_ws), ["b.txt"]);
}

/// Measures headless GPUI new-window creation-to-first-paint latency (for the
/// warm-window pool N/A decision on `LN:warm-window` / `LN:warm-window-lifetime`).
#[gpui_kit::test]
fn measure_new_window_creation_to_first_paint(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let mut samples_us = Vec::new();
    let mut known = vec![fx.handle];
    for _ in 0..10 {
        let t0 = std::time::Instant::now();
        cx.simulate_keystrokes(fx.handle, "ctrl-n");
        let (child, child_ws) = new_window(cx, &known);
        cx.update_window(child, |_, w, cx| w.render_frame(cx))
            .unwrap();
        let elapsed_us = t0.elapsed().as_micros();
        samples_us.push(elapsed_us);
        known.push(child);
        cx.update_window(child, |_, w, _| w.remove_window())
            .unwrap();
        drop(child_ws);
        cx.run_until_parked();
        known.pop();
    }
    samples_us.sort_unstable();
    let median_ms = samples_us[samples_us.len() / 2] as f64 / 1000.0;
    let p95_ms =
        samples_us[(samples_us.len() * 95 / 100).min(samples_us.len() - 1)] as f64 / 1000.0;
    let max_ms = *samples_us.last().unwrap() as f64 / 1000.0;
    eprintln!(
        "gpui headless new-window creation-to-first-paint (n=10): median={median_ms:.2}ms p95={p95_ms:.2}ms max={max_ms:.2}ms"
    );
    assert!(samples_us.len() == 10);
}

/// W-R1: an unreadable `gpui-state.json` (a write torn by a second shell,
/// a hand edit) is never silently replaced by defaults. Launch moves it
/// aside, byte for byte, the first window says where it went, a second
/// window does not repeat it, and the fresh state saves beside the copy.
#[gpui_kit::test]
fn a_corrupt_state_file_is_kept_aside_and_toasted_once(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let store = root.join("gpui-state.json");
    let torn = br#"{"bookmarks":["/lost/unless/kept"],"recent":[{"pa"#.to_vec();
    fs::write(&store, &torn).unwrap();

    let opened = launch(cx, &store, &root);
    let (main, ws) = opened[0].clone();
    let kept: Vec<PathBuf> = fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| s(p).contains("gpui-state.json.corrupt-"))
        .collect();
    assert_eq!(kept.len(), 1, "moved aside: {kept:?}");
    assert_eq!(fs::read(&kept[0]).unwrap(), torn, "byte for byte");
    let shown = toasts(cx, &ws);
    assert!(
        shown.iter().any(|(kind, text)| *kind == ToastKind::Error
            && text.contains("could not be read")
            && text.contains(&kept[0].display().to_string())),
        "{shown:?}"
    );

    keys(cx, main, "ctrl-n");
    let (_, second) = new_window(cx, &[main]);
    assert!(
        toasts(cx, &second)
            .iter()
            .all(|(_, text)| !text.contains("could not be read")),
        "said once"
    );
    // The fresh state is written beside the kept copy, never over it.
    cx.update(|cx| AppState::update_store(cx, |s| s.bookmarks.push("/fresh".into())));
    assert_eq!(
        explorer_gpui::model::store::Store::load(&store).bookmarks,
        ["/fresh"]
    );
    assert_eq!(fs::read(&kept[0]).unwrap(), torn);
}

/// W-R1: a state file that exists but cannot be read (here no read
/// permission) is not corruption. It is not moved aside, the toast says
/// changes will not be saved, and nothing this session writes replaces it
/// (a temp file renamed over it would need only the folder's permission).
#[cfg(unix)]
#[gpui_kit::test]
fn an_unreadable_state_file_is_never_saved_over(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return; // root reads a 000 file; the case cannot be staged
    }
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let store = root.join("gpui-state.json");
    let saved = br#"{"bookmarks":["/the/users/own"]}"#.to_vec();
    fs::write(&store, &saved).unwrap();
    fs::set_permissions(&store, fs::Permissions::from_mode(0o000)).unwrap();

    let opened = launch(cx, &store, &root);
    let (_, ws) = opened[0].clone();
    let shown = toasts(cx, &ws);
    assert!(
        shown.iter().any(|(kind, text)| *kind == ToastKind::Error
            && text.contains("could not be read")
            && text.contains("will not be saved")),
        "{shown:?}"
    );
    cx.update(|cx| AppState::update_store(cx, |s| s.bookmarks.push("/session".into())));
    cx.run_until_parked();
    fs::set_permissions(&store, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(fs::read(&store).unwrap(), saved, "left as it was");
    let names: Vec<String> = fs::read_dir(&root)
        .unwrap()
        .filter_map(|e| e.unwrap().file_name().into_string().ok())
        .filter(|n| n.starts_with("gpui-state.json") || n.starts_with(".gpui-state.json"))
        .collect();
    assert_eq!(names, ["gpui-state.json"], "no copy aside, no temp file");
}

/// Starts the shell on `store` with `launch_dir` as the launch folder.
fn launch_at(
    cx: &mut TestAppContext,
    store: &Path,
    home: &Path,
    launch_dir: Option<&Path>,
) -> Vec<(AnyWindowHandle, Entity<WorkspaceView>)> {
    cx.executor().allow_parking();
    let opened = cx.update(|cx| {
        let mut state = AppState::new(Some(store.to_path_buf()));
        state.settings.new_tab_home = false;
        state.blocking = BlockingPool::Executor;
        state.home = s(home);
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        ui::open_session_windows(launch_dir.map(s), cx)
    });
    for (h, _) in &opened {
        settle(cx, *h);
    }
    opened
}

/// `0b18a53d8` and `planWindowLaunch`: a launch from a terminal in some
/// folder restores the session with its active pane in that folder, going
/// there directly: the saved folder (deleted since) is never visited, so
/// no error and no Back entry. A launch from home or the root restores the
/// saved folder (they name no place in particular).
#[gpui_kit::test]
fn a_launch_folder_replaces_a_stale_saved_pane_but_home_does_not(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let (stale, work, kept) = (root.join("stale"), root.join("work"), root.join("kept"));
    for d in [&stale, &work, &kept] {
        fs::create_dir(d).unwrap();
    }
    let store = root.join("gpui-state.json");
    let (main, ws) = launch_at(cx, &store, &root, None)[0].clone();
    navigate(cx, main, &ws, &stale);
    let saved = root.join("saved.json");
    fs::copy(&store, &saved).unwrap();
    navigate(cx, main, &ws, &kept);
    let saved_kept = root.join("saved-kept.json");
    fs::copy(&store, &saved_kept).unwrap();
    let _ = cx.update_window(main, |_, w, _| w.remove_window());
    drop(ws);
    cx.run_until_parked();
    fs::remove_dir(&stale).unwrap();

    let (h, ws) = launch_at(cx, &saved, &root, Some(&work))[0].clone();
    settle(cx, h);
    let (path, error, back) = ws.read_with(cx, |ws, cx| {
        let st = &ws.active_pane().read(cx).state;
        (
            st.path().to_string(),
            st.error().is_some(),
            st.can_go_back(),
        )
    });
    assert_eq!(path, s(&work));
    assert!(!error, "the stale folder was never loaded");
    assert!(!back, "and never visited");
    let _ = cx.update_window(h, |_, w, _| w.remove_window());
    drop(ws);
    cx.run_until_parked();

    for generic in [root.clone(), PathBuf::from("/")] {
        let copy = root.join("saved-kept-copy.json");
        fs::copy(&saved_kept, &copy).unwrap();
        let (h, ws) = launch_at(cx, &copy, &root, Some(&generic))[0].clone();
        assert_eq!(path_of(cx, &ws), s(&kept), "{generic:?} keeps the session");
        let _ = cx.update_window(h, |_, w, _| w.remove_window());
        drop(ws);
        cx.run_until_parked();
    }
}

/// W-R1 / `native-launch.ts`: a launch another process hands over opens a
/// new window on its folder, over the receiving window, with the path
/// selected in its address bar, as New Window opens one.
#[gpui_kit::test]
fn a_handed_over_launch_opens_a_window_with_the_path_selected(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    cx.update(|cx| {
        ui::route_launch(
            explorer_gpui::domain::launch_routing::LaunchRequest {
                path: s(&alpha),
                new_tab: false,
            },
            cx,
        )
    });
    let (h, ws) = new_window(cx, &[fx.handle]);
    settle(cx, h);
    assert_eq!(path_of(cx, &ws), s(&alpha));
    let (text, selected, focused) = address(cx, h, &ws).expect("address bar open");
    assert_eq!(text, s(&alpha));
    assert_eq!(selected, 0..text.len(), "the whole path selected");
    assert!(focused);
    let parent = bounds_of(cx, fx.handle);
    assert_eq!(
        bounds_of(cx, h).origin,
        point(parent.origin.x + px(30.), parent.origin.y + px(30.))
    );
    assert_eq!(path_of(cx, &fx.ws), s(&fx.root), "the receiver stays");
    assert_eq!(fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()), 1);
}

/// RN-9 (`modal-hidden-tab-ownership.spec.ts`,
/// `delete-dialog-retained-tab.spec.ts`, #1959): a confirmation belongs to
/// the tab whose pane asked for it. A tab opened without user input (a
/// handed-over `--new-tab` launch) while it is open hides it with its tab:
/// it is not drawn there and owns no input, so window shortcuts work; back
/// in the tab that asked it is drawn and owns the keyboard again, and
/// Escape closes it.
#[gpui_kit::test]
fn a_confirmation_stays_in_the_tab_that_asked(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let h = fx.handle;
    let drawn = |cx: &mut TestAppContext| {
        cx.update_window(h, |_, w, _| w.try_find("delete-dialog").is_some())
            .unwrap()
    };
    let tabs = |cx: &mut TestAppContext| fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len());
    let asker = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    keys(cx, h, "n o");
    keys(cx, h, "delete");
    assert!(drawn(cx), "Delete asks");
    cx.update(|cx| {
        ui::route_launch(
            explorer_gpui::domain::launch_routing::LaunchRequest {
                path: s(&fx.root.join("alpha")),
                new_tab: true,
            },
            cx,
        )
    });
    settle(cx, h);
    assert_eq!(tabs(cx), 2, "the launch opened a tab");
    assert_eq!(path_of(cx, &fx.ws), s(&fx.root.join("alpha")));
    assert!(!drawn(cx), "the question stays with its tab");
    keys(cx, h, "ctrl-t");
    assert_eq!(tabs(cx), 3, "nothing hidden owns input: Ctrl+T works");
    keys(cx, h, "ctrl-pageup ctrl-pageup");
    assert_eq!(
        fx.ws.read_with(cx, |ws, _| ws.workspace().active_index()),
        0
    );
    assert!(drawn(cx), "back in the tab that asked, it is shown");
    keys(cx, h, "ctrl-t");
    assert_eq!(tabs(cx), 3, "and owns input again");
    keys(cx, h, "escape");
    assert!(!drawn(cx), "Escape closes it");
    assert!(fx.root.join("notes.txt").exists(), "nothing was deleted");
    keys(cx, h, "ctrl-t");
    assert_eq!(tabs(cx), 4, "shortcuts work after it closed");

    // A question asked while its tab is hidden (the trash-unavailable
    // re-ask, `delete-dialog-retained-tab.spec.ts`) waits for that tab.
    let entries = vec![(s(&fx.root.join("notes.txt")), false)];
    cx.update_window(h, |_, w, cx| {
        ui::dialogs::confirm_delete(asker.downgrade(), entries, true, w, cx)
    })
    .unwrap();
    settle(cx, h);
    assert!(!drawn(cx), "not over the tab on screen");
    keys(cx, h, "ctrl-t");
    assert_eq!(tabs(cx), 5, "nor owning its input");
    for _ in 0..4 {
        keys(cx, h, "ctrl-pageup");
    }
    assert_eq!(
        fx.ws.read_with(cx, |ws, _| ws.workspace().active_index()),
        0
    );
    assert!(drawn(cx), "shown in the tab that asked");
    keys(cx, h, "escape");
    assert!(!drawn(cx));
}

/// RN-12 (`pane-dialogs.spec.ts`): closing the pane that asked closes its
/// confirmation. Its tab, hidden behind a handed-over launch, is closed
/// from the new one: the question goes with it and never comes back.
#[gpui_kit::test]
fn closing_the_tab_that_asked_retires_its_confirmation(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let h = fx.handle;
    keys(cx, h, "n o");
    keys(cx, h, "delete");
    cx.update(|cx| {
        ui::route_launch(
            explorer_gpui::domain::launch_routing::LaunchRequest {
                path: s(&fx.root.join("alpha")),
                new_tab: true,
            },
            cx,
        )
    });
    settle(cx, h);
    cx.dispatch_action(h, explorer_gpui::ui::workspace::TabAction::CloseOthers(1));
    settle(cx, h);
    assert_eq!(fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()), 1);
    let client = fx.ws.read_with(cx, |ws, _| ws.client_id());
    assert!(
        !cx.update(|cx| ui::modal::is_open_in(client, cx)),
        "the closed tab's question is gone"
    );
    assert!(cx
        .update_window(h, |_, w, _| w.try_find("delete-dialog").is_none())
        .unwrap());
    keys(cx, h, "ctrl-t");
    assert_eq!(fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()), 2);
    assert!(fx.root.join("notes.txt").exists(), "nothing was deleted");
}

/// W-R1: once the app is quitting, a handed-over launch is refused (and so
/// left unanswered for the other process to retry) instead of opening a
/// window the quit would close.
#[gpui_kit::test]
fn a_quitting_app_refuses_handed_over_launches(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let request = explorer_gpui::domain::launch_routing::LaunchRequest {
        path: s(&fx.root.join("alpha")),
        new_tab: false,
    };
    cx.update(AppState::app_quitting);
    assert!(!cx.update(|cx| ui::route_launch(request, cx)));
    settle(cx, fx.handle);
    assert_eq!(cx.windows().len(), 1, "no window opened");
}

/// `--new-tab` (#1478): the folder opens as a tab of the focused window,
/// or, while another app has the focus, of the Explorer window the user
/// focused last, not of whichever window opened first; an invalid request
/// opens nothing.
#[gpui_kit::test]
fn a_handed_over_new_tab_launch_opens_in_the_last_focused_window(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, fx.handle, "ctrl-n");
    let (second, second_ws) = new_window(cx, &[fx.handle]);
    press(cx, second, "escape");
    // The user goes back to the first window.
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    settle(cx, fx.handle);
    let beta = fx.root.join("beta");
    let request = |path: String| explorer_gpui::domain::launch_routing::LaunchRequest {
        path,
        new_tab: true,
    };
    cx.update(|cx| ui::route_launch(request(s(&beta)), cx));
    settle(cx, fx.handle);
    assert_eq!(cx.windows().len(), 2, "no new window");
    assert_eq!(fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()), 2);
    assert_eq!(path_of(cx, &fx.ws), s(&beta), "the new tab is active");
    assert_eq!(
        second_ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        1
    );

    // Now the second window was focused last, and then another app took
    // the focus: no Explorer window is active, so the focus history
    // decides (not the oldest window).
    cx.update_window(second, |_, w, _| w.activate_window())
        .unwrap();
    settle(cx, second);
    gpui_kit::VisualTestContext::from_window(second, cx).deactivate_window();
    assert_eq!(
        cx.update(|cx| cx.active_window()),
        None,
        "another app is focused"
    );
    let alpha = fx.root.join("alpha");
    cx.update(|cx| ui::route_launch(request(s(&alpha)), cx));
    settle(cx, second);
    assert_eq!(
        second_ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        2
    );
    assert_eq!(path_of(cx, &second_ws), s(&alpha));

    cx.update(|cx| ui::route_launch(request("bad\0path".into()), cx));
    settle(cx, second);
    assert_eq!(cx.windows().len(), 2);
    assert_eq!(
        second_ws.read_with(cx, |ws, _| ws.workspace().tabs().len()),
        2
    );
}

/// KIT-B-R11 review: a menu holds back tooltips in its own window only
/// (each WebView window is its own page), and a closed window's menu,
/// still alive in a view that outlives the window, holds back none and
/// leaves no state behind when it finally goes.
#[gpui_kit::test]
fn a_menu_holds_back_tooltips_only_in_its_own_window(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, fx.handle, "ctrl-n");
    let (child, _child_ws) = new_window(cx, &[fx.handle]);
    settle(cx, child);
    let tooltip = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_millis(600));
        settle(cx, child);
        cx.update_window(child, |_, w, _| w.try_find("tooltip").is_some())
            .unwrap()
    };
    let hover = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(child, |_, w, cx| w.hover(id, cx)).unwrap();
        settle(cx, child);
    };
    let notes = entry_id(&fx.root.join("notes.txt"));
    cx.update_window(fx.handle, |_, w, cx| w.right_click(notes, cx))
        .unwrap();
    settle(cx, fx.handle);
    assert!(cx
        .update_window(fx.handle, |_, w, _| w.try_find("popup-menu").is_some())
        .unwrap());
    hover(cx, "up");
    assert!(tooltip(cx), "the other window's tooltip shows");
    hover(cx, "sidebar");

    // The first window closes with its menu open; `fx.ws` still holds the
    // view, and with it the menu.
    let client = fx.handle.window_id().as_u64();
    cx.update_window(fx.handle, |_, w, _| w.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(fx.ws.read_with(cx, |_, _| true), "the view is still alive");
    assert!(!cx.update(|cx| ui::tooltip::tracks_window(client, cx)));
    hover(cx, "up");
    assert!(tooltip(cx), "a closed window's menu holds back nothing");
    // The menu goes late: it puts no state back for the closed window.
    drop(fx);
    cx.run_until_parked();
    assert!(!cx.update(|cx| ui::tooltip::tracks_window(client, cx)));
}

/// W-R2: macOS `on_reopen` (`ui::reopen`) reopens the session's last window
/// when all workspace windows have closed, and activates an existing window
/// without opening a duplicate when one is already open.
#[gpui_kit::test]
fn reopen_restores_the_last_closed_session_window_and_never_duplicates_an_open_one(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    navigate(cx, fx.handle, &fx.ws, &alpha);
    assert_eq!(path_of(cx, &fx.ws), s(&alpha));

    // Reopen while a window is open: no duplicate window.
    let dup = cx.update(ui::reopen);
    assert!(dup.is_empty(), "open window: no duplicate");
    assert_eq!(cx.windows().len(), 1);

    // Close the last window: `AppState::window_closed` preserves it in
    // `store.session` for the next launch / macOS reopen.
    cx.update_window(fx.handle, |_, w, _| w.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(cx.windows().is_empty(), "all windows closed");

    // Dock click (`on_reopen`) restores the session's window at `alpha`.
    let reopened = cx.update(ui::reopen);
    assert_eq!(reopened.len(), 1, "reopened the saved session window");
    let (reopened_handle, reopened_ws) = reopened.into_iter().next().unwrap();
    settle(cx, reopened_handle);
    assert_eq!(path_of(cx, &reopened_ws), s(&alpha));
}

/// Every listed name in each pane of the active tab, in pane order.
fn names_per_pane(cx: &mut TestAppContext, ws: &Entity<WorkspaceView>) -> Vec<Vec<String>> {
    ws.read_with(cx, |ws, cx| {
        ws.workspace()
            .active_tab()
            .panes()
            .iter()
            .map(|id| {
                let st = &ws.pane(*id).expect("pane").read(cx).state;
                (0..st.len())
                    .map(|i| explorer_gpui::domain::paths::basename(&st.path_at(i)).to_string())
                    .collect()
            })
            .collect()
    })
}

/// The paths the active pane's Source Control panel lists, or `None` while
/// the panel is not shown.
fn scm_paths(cx: &mut TestAppContext, ws: &Entity<WorkspaceView>) -> Option<Vec<String>> {
    use explorer_gpui::domain::git::Section;
    ws.read_with(cx, |ws, cx| {
        let panel = ws.active_pane().read(cx).scm_panel(cx)?;
        Some(panel.read_with(cx, |p, _| {
            Section::ALL
                .iter()
                .flat_map(|s| p.state().rows(*s).into_iter().map(|r| r.path.clone()))
                .collect()
        }))
    })
}

/// `LN:pane-lifetime` (`pane-session-lifecycle.spec.ts`): closing a split
/// pane and restoring it re-attaches its watches. An external change in
/// either pane's folder lists in that pane, and the restored pane's Source
/// Control panel sees a live git change.
#[gpui_kit::test]
fn a_restored_pane_and_its_sibling_still_see_external_changes(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |state| state.settings.show_git_status = true);
    let repo = fx.root.join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    fs::write(repo.join("tracked.txt"), "x").unwrap();
    git(&repo, &["add", "-A"]);
    git(
        &repo,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "-m",
            "init",
        ],
    );

    run(cx, fx.handle, CommandId::NewPane);
    navigate(cx, fx.handle, &fx.ws, &repo);
    keys(cx, fx.handle, "ctrl-shift-g");
    assert!(scm_paths(cx, &fx.ws).is_some(), "the panel opened");
    keys(cx, fx.handle, "ctrl-w");
    keys(cx, fx.handle, "ctrl-shift-t");
    assert_eq!(path_of(cx, &fx.ws), s(&repo), "the pane came back");
    if scm_paths(cx, &fx.ws).is_none() {
        keys(cx, fx.handle, "ctrl-shift-g");
    }
    assert_eq!(scm_paths(cx, &fx.ws), Some(vec![]), "a clean repository");

    fs::write(repo.join("fresh.txt"), "new").unwrap();
    fs::write(fx.root.join("outside.txt"), "new").unwrap();
    fx.watcher.changed(&repo);
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx, fx.handle);
    settle(cx, fx.handle);

    let panes = names_per_pane(cx, &fx.ws);
    assert_eq!(panes.len(), 2);
    assert!(
        panes.iter().any(|n| n == &["fresh.txt", "tracked.txt"]),
        "the restored pane lists the new file: {panes:?}"
    );
    assert!(
        panes.iter().any(|n| n.contains(&"outside.txt".to_string())),
        "the sibling pane lists its folder's new file: {panes:?}"
    );
    assert_eq!(
        scm_paths(cx, &fx.ws),
        Some(vec!["fresh.txt".to_string()]),
        "the restored Source Control view saw the git change"
    );
}

/// `LB:compress-refresh`: an archive made in one window shows in another
/// window listing the same folder, with no watcher event (the platform's
/// affected-folders publication is app-wide, not the originating pane's).
#[gpui_kit::test]
fn a_zip_made_in_one_window_appears_in_another_on_the_same_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, fx.handle, "ctrl-n");
    let (other, other_ws) = new_window(cx, &[fx.handle]);
    settle(cx, other);
    assert_eq!(path_of(cx, &other_ws), s(&fx.root));
    assert!(!names_in(cx, &other_ws).contains(&"notes.zip".to_string()));

    let id = format!("entry-{}", s(&fx.root.join("notes.txt")));
    cx.update_window(fx.handle, |_, w, cx| w.right_click(id.clone(), cx))
        .unwrap();
    settle(cx, fx.handle);
    // 4×2 tile grid(0..8), ─(8), Compress to ZIP(9).
    cx.update_window(fx.handle, |_, w, cx| w.within("popup-menu").click(9, cx))
        .unwrap();
    for _ in 0..1000 {
        settle(cx, fx.handle);
        settle(cx, other);
        if names_in(cx, &fx.ws).contains(&"notes.zip".to_string()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(fx.root.join("notes.zip").is_file());
    for _ in 0..100 {
        settle(cx, other);
        if names_in(cx, &other_ws).contains(&"notes.zip".to_string()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        names_in(cx, &other_ws).contains(&"notes.zip".to_string()),
        "the other window lists the archive: {:?}",
        names_in(cx, &other_ws)
    );
}

/// Presses tab `index` in `handle` and drags it in six steps to `to`
/// (window pixels), the button held throughout.
fn drag_tab(cx: &mut TestAppContext, handle: AnyWindowHandle, index: usize, to: Point<Pixels>) {
    use gpui_kit::{InputEvent as _, Modifiers, MouseDownEvent, MouseMoveEvent};
    let from = tab_centre(cx, handle, index);
    let dispatch = |cx: &mut TestAppContext, ev: gpui_kit::PlatformInput| {
        cx.update_window(handle, |_, w, cx| w.dispatch_event(ev, cx))
            .unwrap();
        settle(cx, handle);
    };
    let held = |position, pressed_button| MouseMoveEvent {
        position,
        pressed_button,
        modifiers: Modifiers::default(),
    };
    dispatch(cx, held(from, None).to_platform_input());
    dispatch(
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
    for step in 1..=6 {
        let f = step as f32 / 6.0;
        let p = point(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f);
        dispatch(cx, held(p, Some(MouseButton::Left)).to_platform_input());
    }
}

fn tab_centre(cx: &mut TestAppContext, handle: AnyWindowHandle, index: usize) -> Point<Pixels> {
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.find(("tab", index)).bounds().center()
    })
    .unwrap()
}

fn tab_paths(cx: &mut TestAppContext, ws: &Entity<WorkspaceView>) -> Vec<String> {
    ws.read_with(cx, |ws, cx| {
        (0..ws.workspace().tabs().len())
            .map(|i| {
                ws.capture_tab(i, cx)
                    .map(|(saved, _)| saved.active_path().to_string())
                    .unwrap_or_default()
            })
            .collect()
    })
}

#[cfg(target_os = "linux")]
fn platform_drop(cx: &mut TestAppContext, on: AnyWindowHandle, at: Point<Pixels>) {
    use gpui_kit::{ExternalPaths, FileDropEvent};
    let mut vcx = gpui_kit::VisualTestContext::from_window(on, cx);
    vcx.simulate_event(FileDropEvent::Entered {
        position: at,
        paths: ExternalPaths(Default::default()),
    });
    vcx.simulate_event(FileDropEvent::Pending { position: at });
    vcx.simulate_event(FileDropEvent::Submit { position: at });
    settle(cx, on);
}

#[cfg(target_os = "linux")]
fn platform_drag_ended(cx: &mut TestAppContext, source: AnyWindowHandle) {
    let ev = gpui_kit::PlatformInput::FileDrop(gpui_kit::FileDropEvent::Ended);
    cx.update_window(source, |_, w, cx| w.dispatch_event(ev, cx))
        .unwrap();
    settle(cx, source);
}

/// The maintainer's check 2026-12-20 on Hyprland: a tab pulled out of its
/// window made a window at once, always in the same place, so it could
/// never reach another window's strip. Now it floats, and where the
/// platform carries it between windows (Wayland: `InApp`, which only this
/// process accepts) the window it is dropped on takes it: on its strip
/// where it was dropped, anywhere else after its tabs (`sendTabToWindow`).
/// No window opens, and the source keeps its other tab.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn a_tab_carried_to_another_window_lands_where_it_is_dropped(cx: &mut TestAppContext) {
    for onto_strip in [true, false] {
        let fx = fixture(cx);
        let (alpha, beta) = (fx.root.join("alpha"), fx.root.join("beta"));
        cx.set_start_external_drag_result(fx.handle, true);
        run(cx, fx.handle, CommandId::NewTab);
        navigate(cx, fx.handle, &fx.ws, &alpha);
        keys(cx, fx.handle, "ctrl-n");
        let (child, child_ws) = new_window(cx, &[fx.handle]);
        settle(cx, child);
        press(cx, child, "escape");
        navigate(cx, child, &child_ws, &fx.root);
        run(cx, child, CommandId::NewTab);
        navigate(cx, child, &child_ws, &beta);
        let before = tab_paths(cx, &child_ws);
        assert_eq!(before, [s(&fx.root), s(&beta)]);

        let outside = point(px(1400.), tab_centre(cx, fx.handle, 1).y);
        drag_tab(cx, fx.handle, 1, outside);
        let offered = cx.external_drags(fx.handle);
        assert!(
            matches!(
                offered.as_slice(),
                [gpui_kit::ExternalDragPayload::InApp(_)]
            ),
            "the platform carries the tab as an in-app drag: {offered:?}"
        );
        assert_eq!(cx.windows().len(), 2, "no window opened mid-drag");

        let first = tab_centre(cx, child, 0);
        let at = if onto_strip {
            // The left half of the child's first tab.
            point(first.x - px(20.), first.y)
        } else {
            point(first.x, first.y + px(300.))
        };
        platform_drop(cx, child, at);
        platform_drag_ended(cx, fx.handle);
        cx.run_until_parked();

        let want: Vec<String> = if onto_strip {
            vec![s(&alpha), s(&fx.root), s(&beta)]
        } else {
            vec![s(&fx.root), s(&beta), s(&alpha)]
        };
        assert_eq!(tab_paths(cx, &child_ws), want, "onto strip: {onto_strip}");
        assert_eq!(
            tab_paths(cx, &fx.ws),
            [s(&fx.root)],
            "the source keeps its other tab"
        );
        assert_eq!(cx.windows().len(), 2, "no window opened");
        assert!(!cx.update(|cx| cx.has_active_drag()));
        for h in [fx.handle, child] {
            let _ = cx.update_window(h, |_, w, _| w.remove_window());
        }
        drop((fx, child_ws));
        cx.run_until_parked();
    }
}

/// Carried out of every window and dropped there (or cancelled), the tab
/// becomes a window of its own once the platform ends the drag, with its
/// path selected; the source keeps its other tab.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn a_tab_carried_outside_every_window_becomes_a_window_on_release(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    cx.set_start_external_drag_result(fx.handle, true);
    run(cx, fx.handle, CommandId::NewTab);
    navigate(cx, fx.handle, &fx.ws, &alpha);
    let outside = point(px(1400.), tab_centre(cx, fx.handle, 1).y);
    drag_tab(cx, fx.handle, 1, outside);
    assert_eq!(cx.windows().len(), 1, "no window before the drag ends");
    platform_drag_ended(cx, fx.handle);
    cx.run_until_parked();

    assert_eq!(tab_paths(cx, &fx.ws), [s(&fx.root)]);
    let (child, child_ws) = new_window(cx, &[fx.handle]);
    settle(cx, child);
    assert_eq!(path_of(cx, &child_ws), s(&alpha));
    let want = s(&alpha);
    assert_eq!(
        address(cx, child, &child_ws),
        Some((want.clone(), 0..want.len(), true)),
        "the new window selected its moved path"
    );
}

/// Pulled off its strip and brought back onto it before the release, the
/// tab goes where it is dropped, and no window opens.
#[gpui_kit::test]
fn a_floating_tab_dropped_back_on_its_strip_moves_there(cx: &mut TestAppContext) {
    use gpui_kit::{InputEvent as _, Modifiers, MouseMoveEvent, MouseUpEvent};
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    run(cx, fx.handle, CommandId::NewTab);
    navigate(cx, fx.handle, &fx.ws, &alpha);
    let first = tab_centre(cx, fx.handle, 0);
    let below = point(first.x, first.y + px(200.));
    drag_tab(cx, fx.handle, 1, below);
    assert!(cx.update(|cx| cx.has_active_drag()), "the tab floats");
    let onto = point(first.x - px(20.), first.y);
    for ev in [
        MouseMoveEvent {
            position: onto,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }
        .to_platform_input(),
        MouseUpEvent {
            button: MouseButton::Left,
            position: onto,
            modifiers: Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input(),
    ] {
        cx.update_window(fx.handle, |_, w, cx| w.dispatch_event(ev, cx))
            .unwrap();
        settle(cx, fx.handle);
    }
    cx.run_until_parked();
    assert_eq!(tab_paths(cx, &fx.ws), [s(&alpha), s(&fx.root)]);
    assert_eq!(cx.windows().len(), 1, "no window opened");
    assert!(!cx.update(|cx| cx.has_active_drag()));
}

/// Carried over another window, the tab shows one ghost: the platform's
/// drag icon, which that window does not draw again under it (AUD-5, as
/// over the source window).
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn a_carried_tab_over_another_window_shows_only_the_platforms_ghost(cx: &mut TestAppContext) {
    use gpui_kit::{ExternalPaths, FileDropEvent};
    let fx = fixture(cx);
    cx.set_start_external_drag_result(fx.handle, true);
    cx.set_shows_external_drag_image(fx.handle, true);
    run(cx, fx.handle, CommandId::NewTab);
    navigate(cx, fx.handle, &fx.ws, &fx.root.join("alpha"));
    keys(cx, fx.handle, "ctrl-n");
    let (child, _child_ws) = new_window(cx, &[fx.handle]);
    settle(cx, child);
    let outside = point(px(1400.), tab_centre(cx, fx.handle, 1).y);
    drag_tab(cx, fx.handle, 1, outside);
    assert!(
        cx.external_drags(fx.handle)
            .iter()
            .any(|p| p.image().is_some()),
        "the platform shows the tab's ghost"
    );
    let over = point(px(300.), px(300.));
    let mut vcx = gpui_kit::VisualTestContext::from_window(child, cx);
    vcx.simulate_event(FileDropEvent::Entered {
        position: over,
        paths: ExternalPaths(Default::default()),
    });
    vcx.simulate_event(FileDropEvent::Pending { position: over });
    settle(cx, child);
    assert!(
        cx.update(|cx| cx.has_active_drag()),
        "the child holds the drag"
    );
    let drawn = cx
        .update_window(child, |_, w, cx| {
            w.render_frame(cx);
            w.try_find("tab-drag-ghost").is_some()
        })
        .unwrap();
    assert!(
        !drawn,
        "the child draws no second ghost under the platform's"
    );
}

/// #2280: where the app keeps the drag (Windows), a tab dragged out of its
/// window goes on showing its ghost, drawn by the platform over every
/// window. Back inside, the window draws it again; it goes with the drag,
/// released or cancelled.
#[gpui_kit::test]
fn a_tab_dragged_outside_its_window_keeps_its_ghost(cx: &mut TestAppContext) {
    use gpui_kit::{InputEvent as _, Modifiers, MouseMoveEvent};
    let fx = fixture(cx);
    run(cx, fx.handle, CommandId::NewTab);
    let inside = tab_centre(cx, fx.handle, 1);
    let outside = point(px(1400.), inside.y);
    let ghost = |cx: &mut TestAppContext| {
        let drawn = cx
            .update_window(fx.handle, |_, w, cx| {
                w.render_frame(cx);
                w.try_find("tab-drag-ghost").is_some()
            })
            .unwrap();
        (drawn, cx.drag_image_shown(fx.handle))
    };
    let move_to = |cx: &mut TestAppContext, position| {
        let ev = MouseMoveEvent {
            position,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        };
        cx.update_window(fx.handle, |_, w, cx| {
            w.dispatch_event(ev.to_platform_input(), cx)
        })
        .unwrap();
    };
    drag_tab(cx, fx.handle, 1, outside);
    assert_eq!(ghost(cx), (false, Some(true)), "outside: the platform's");
    move_to(cx, inside);
    assert_eq!(ghost(cx), (true, Some(false)), "inside: the window's");
    move_to(cx, outside);
    assert_eq!(ghost(cx), (false, Some(true)), "outside again");
    keys(cx, fx.handle, "escape");
    assert_eq!(ghost(cx), (false, None), "cancelled");
}

/// A tab still in its strip is a reorder of its own window: another window
/// that redraws meanwhile, the pointer last seen over it, shows neither a
/// ghost nor a landing.
#[gpui_kit::test]
fn a_reorder_shows_nothing_in_another_window(cx: &mut TestAppContext) {
    use gpui_kit::{InputEvent as _, Modifiers, MouseMoveEvent};
    let fx = fixture(cx);
    run(cx, fx.handle, CommandId::NewTab);
    keys(cx, fx.handle, "ctrl-n");
    let (child, child_ws) = new_window(cx, &[fx.handle]);
    settle(cx, child);
    press(cx, child, "escape");
    run(cx, child, CommandId::NewTab);
    let at = tab_centre(cx, child, 0);
    let hover = MouseMoveEvent {
        position: at,
        pressed_button: None,
        modifiers: Modifiers::default(),
    };
    cx.update_window(child, |_, w, cx| {
        w.dispatch_event(hover.to_platform_input(), cx)
    })
    .unwrap();
    let first = tab_centre(cx, fx.handle, 0);
    drag_tab(cx, fx.handle, 1, first);
    let shown = |cx: &mut TestAppContext, h: AnyWindowHandle| {
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            (
                w.try_find("tab-drag-ghost").is_some(),
                w.try_find("tab-landing").is_some(),
            )
        })
        .unwrap()
    };
    assert_eq!(shown(cx, fx.handle), (true, false), "the source's ghost");
    assert_eq!(shown(cx, child), (false, false));
    drop(child_ws);
}

/// A tab carried out of its window is the one that leaves, even when a tab
/// before it closed meanwhile.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn a_carried_tab_leaves_though_an_earlier_tab_closed_meanwhile(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let (alpha, beta) = (fx.root.join("alpha"), fx.root.join("beta"));
    cx.set_start_external_drag_result(fx.handle, true);
    for dir in [&alpha, &beta] {
        run(cx, fx.handle, CommandId::NewTab);
        navigate(cx, fx.handle, &fx.ws, dir);
    }
    run(cx, fx.handle, CommandId::NextTab);
    assert_eq!(path_of(cx, &fx.ws), s(&fx.root), "the first tab is active");
    let outside = point(px(1400.), tab_centre(cx, fx.handle, 1).y);
    drag_tab(cx, fx.handle, 1, outside);
    keys(cx, fx.handle, "ctrl-w");
    assert_eq!(tab_paths(cx, &fx.ws), [s(&alpha), s(&beta)]);
    platform_drag_ended(cx, fx.handle);
    cx.run_until_parked();
    assert_eq!(tab_paths(cx, &fx.ws), [s(&beta)]);
    let (_, child_ws) = new_window(cx, &[fx.handle]);
    assert_eq!(path_of(cx, &child_ws), s(&alpha));
}

/// Another button released while the tab floats (a right click mid-drag)
/// does not drop it: only the left button's release does.
#[gpui_kit::test]
fn another_buttons_release_does_not_drop_a_floating_tab(cx: &mut TestAppContext) {
    use gpui_kit::{InputEvent as _, Modifiers, MouseUpEvent};
    let fx = fixture(cx);
    run(cx, fx.handle, CommandId::NewTab);
    navigate(cx, fx.handle, &fx.ws, &fx.root.join("alpha"));
    let first = tab_centre(cx, fx.handle, 0);
    let below = point(first.x, first.y + px(200.));
    drag_tab(cx, fx.handle, 1, below);
    let up = MouseUpEvent {
        button: MouseButton::Right,
        position: below,
        modifiers: Modifiers::default(),
        click_count: 1,
    }
    .to_platform_input();
    cx.update_window(fx.handle, |_, w, cx| w.dispatch_event(up, cx))
        .unwrap();
    settle(cx, fx.handle);
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1, "no window opened");
    assert_eq!(fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()), 2);
    assert!(cx.update(|cx| cx.has_active_drag()), "the tab still floats");
}

/// The maintainer's checks 2026-12-20: nothing showed that a release would
/// move the tab into another window, then an accent bar did, "too crude".
/// As the WebView's reorder shows a landing (`.tab-list.reordering`), the
/// tabs make way: over another window's strip the tabs from the pointer on
/// move right, opening a gap where a dimmed, outlined stand-in of the tab
/// sits; over its content the gap opens after the last tab. Back over its
/// own strip the tabs it passes move aside. Each is there on the next frame. The window it left shows no
/// stand-in, and once released nothing stays shifted.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn a_carried_tab_shows_where_it_would_land(cx: &mut TestAppContext) {
    use gpui_kit::{ExternalPaths, FileDropEvent};
    let fx = fixture(cx);
    cx.set_start_external_drag_result(fx.handle, true);
    run(cx, fx.handle, CommandId::NewTab);
    navigate(cx, fx.handle, &fx.ws, &fx.root.join("alpha"));
    keys(cx, fx.handle, "ctrl-n");
    let (child, child_ws) = new_window(cx, &[fx.handle]);
    settle(cx, child);
    press(cx, child, "escape");
    run(cx, child, CommandId::NewTab);
    navigate(cx, child, &child_ws, &fx.root.join("beta"));
    let frame = |cx: &mut TestAppContext, h: AnyWindowHandle, ms: u64| {
        cx.executor().advance_clock(Duration::from_millis(ms));
        cx.update_window(h, |_, w, cx| {
            w.render_frame(cx);
            (
                w.try_find("tab-landing").map(|el| el.bounds()),
                w.find(("tab", 0usize)).bounds(),
                w.find(("tab", 1usize)).bounds(),
            )
        })
        .unwrap()
    };
    cx.update(|cx| cx.set_reduce_motion(false));
    let (_, first, last) = frame(cx, child, 0);
    let (_, own_first, _) = frame(cx, fx.handle, 0);
    let outside = point(px(1400.), tab_centre(cx, fx.handle, 1).y);
    drag_tab(cx, fx.handle, 1, outside);

    let over_strip = point(first.center().x - px(20.), first.center().y);
    let mut vcx = gpui_kit::VisualTestContext::from_window(child, cx);
    vcx.simulate_event(FileDropEvent::Entered {
        position: over_strip,
        paths: ExternalPaths(Default::default()),
    });
    vcx.simulate_event(FileDropEvent::Pending {
        position: over_strip,
    });
    let (stand_in, moved, moved_last) = frame(cx, child, 0);
    let room = moved.left() - first.left();
    assert!(
        room > first.size.width * 0.5,
        "the tabs make way: {moved:?} from {first:?}"
    );
    assert!(
        (moved_last.left() - last.left() - room).abs() <= px(1.),
        "every tab after the place moves: {moved_last:?}"
    );
    let stand_in = stand_in.expect("a stand-in over the other window's strip");
    assert!(
        (stand_in.left() - first.left()).abs() <= px(2.)
            && stand_in.right() <= moved.left() + px(1.),
        "in the gap before the first tab: {stand_in:?}, tabs from {moved:?}"
    );

    let over_content = point(first.center().x, first.center().y + px(300.));
    let mut vcx = gpui_kit::VisualTestContext::from_window(child, cx);
    vcx.simulate_event(FileDropEvent::Pending {
        position: over_content,
    });
    let (stand_in, back, _) = frame(cx, child, 0);
    assert!(
        (back.left() - first.left()).abs() <= px(1.),
        "over the content the tabs stay: {back:?} vs {first:?}"
    );
    let stand_in = stand_in.expect("a stand-in over the other window's content");
    assert!(
        stand_in.left() >= last.right() - px(1.) && stand_in.left() <= last.right() + px(8.),
        "after the last tab: {stand_in:?} vs {last:?}"
    );
    assert_eq!(
        frame(cx, fx.handle, 0).0,
        None,
        "no stand-in in the window it left"
    );

    // Back over its own strip, the tab it passes moves aside.
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    let home = point(own_first.left() + px(10.), own_first.center().y);
    vcx.simulate_event(FileDropEvent::Entered {
        position: home,
        paths: ExternalPaths(Default::default()),
    });
    vcx.simulate_event(FileDropEvent::Pending { position: home });
    let (stand_in, passed, _) = frame(cx, fx.handle, 0);
    assert!(
        passed.left() > own_first.left() + own_first.size.width * 0.5,
        "the tab it passes moves aside: {passed:?} from {own_first:?}"
    );
    assert_eq!(stand_in, None, "its own strip shows the tab itself");
    // Released there, it moves first, and nothing stays shifted.
    platform_drop(cx, fx.handle, home);
    let (_, first_now, _) = frame(cx, fx.handle, 0);
    assert!(
        (first_now.left() - own_first.left()).abs() <= px(1.),
        "the strip lays out at rest: {first_now:?} vs {own_first:?}"
    );
    assert!(
        tab_paths(cx, &fx.ws)[0].ends_with("alpha"),
        "it moved first"
    );
    let (_, child_first, _) = frame(cx, child, 0);
    assert_eq!(child_first, first, "the other strip is back at rest");
}

/// #2110: `showPreviewPane` lives in the shared settings, yet a window only
/// changes it through its own toggle: another window's toggle, or an edit
/// of the file, leaves an open window as it was. A window opened later
/// starts from the last value written.
#[gpui_kit::test]
fn the_preview_pane_toggles_in_one_window_only(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |st| st.settings.show_preview_pane = false);
    keys(cx, fx.handle, "ctrl-n");
    let (child, _) = new_window(cx, &[fx.handle]);
    settle(cx, child);
    let shown = |cx: &mut TestAppContext, h: AnyWindowHandle| {
        cx.update_window(h, |_, w, _| w.try_find("preview-dock").is_some())
            .unwrap()
    };
    assert!(!shown(cx, fx.handle) && !shown(cx, child));

    run(cx, fx.handle, CommandId::TogglePreviewPane);
    assert!(shown(cx, fx.handle), "the window that toggled shows it");
    assert!(!shown(cx, child), "the other window is left alone");
    // The other window's palette badge reads its own pane, not the file.
    run(cx, child, CommandId::CommandPalette);
    cx.simulate_input(child, "toggle preview pane");
    settle(cx, child);
    let badge = cx
        .update_window(child, |_, w, _| {
            let id: gpui_kit::ElementId = ("palette-toggle", 0usize).into();
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| t.visible() && t.path().contains(&id))
                .map(|t| t.text().to_string())
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(badge, ["off"], "the child's badge follows its own pane");
    keys(cx, child, "escape");
    settle(cx, child);

    run(cx, child, CommandId::TogglePreviewPane);
    assert!(shown(cx, child), "its own toggle shows it");
    assert!(shown(cx, fx.handle), "and the first keeps its own");
    run(cx, child, CommandId::TogglePreviewPane);
    assert!(!shown(cx, child) && shown(cx, fx.handle));

    // The last value written is the next window's start.
    run(cx, fx.handle, CommandId::TogglePreviewPane);
    run(cx, fx.handle, CommandId::TogglePreviewPane);
    keys(cx, fx.handle, "ctrl-n");
    let (third, _) = new_window(cx, &[fx.handle, child]);
    settle(cx, third);
    assert!(
        shown(cx, third),
        "a new window starts from the file's value"
    );
    assert!(!shown(cx, child), "and the old ones keep theirs");
}

/// #2296: the app reopens where it was closed. A window restored from the
/// session opens at its saved frame, moving and sizing it updates that frame,
/// and the next launch opens it there again, not centred at the default size.
#[gpui_kit::test]
fn a_window_reopens_where_it_was_closed(cx: &mut TestAppContext) {
    use explorer_gpui::domain::window_session::{SavedFrame, SavedTab, SavedWindow};
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    cx.executor().allow_parking();
    let launch = |cx: &mut TestAppContext| {
        let opened = cx.update(|cx| ui::open_session_windows(None, cx));
        let handle = opened[0].0;
        settle(cx, handle);
        handle
    };
    let bounds = |cx: &mut TestAppContext, handle: AnyWindowHandle| {
        cx.update_window(handle, |_, w, _| w.bounds()).unwrap()
    };
    let saved = |cx: &mut TestAppContext| {
        cx.read(|cx| AppState::get(cx).store.session[0].frame.clone())
            .expect("the session keeps the window's frame")
    };
    cx.update(|cx| {
        let mut state = AppState::new(None);
        state.settings.new_tab_home = false;
        state.blocking = BlockingPool::Executor;
        state.home = s(&root);
        state.watcher = Rc::new(ManualWatcher::default());
        let display = cx.primary_display().unwrap().uuid().unwrap().to_string();
        let mut win = SavedWindow::single(SavedTab::single(s(&root), None));
        win.frame = Some(SavedFrame {
            x: 100.,
            y: 120.,
            width: 900.,
            height: 600.,
            maximized: false,
            display: Some(display),
        });
        state.store.session = vec![win];
        ui::init(state, cx);
        cx.set_reduce_motion(true);
    });
    let at = |w: f32, h: f32| Bounds {
        origin: point(px(100.), px(120.)),
        size: size(px(w), px(h)),
    };
    let first = launch(cx);
    assert_eq!(bounds(cx, first), at(900., 600.));

    cx.simulate_window_resize(first, size(px(1000.), px(700.)));
    settle(cx, first);
    assert_eq!((saved(cx).width, saved(cx).height), (1000., 700.));

    cx.update_window(first, |_, w, _| w.remove_window())
        .unwrap();
    cx.run_until_parked();
    let second = launch(cx);
    assert_eq!(bounds(cx, second), at(1000., 700.), "the next launch");
    cx.update_window(second, |_, w, _| w.remove_window())
        .unwrap();
    cx.run_until_parked();

    // Its display was unplugged: the same size, in the middle of the main one.
    cx.update(|cx| {
        let session = &mut cx.global_mut::<AppState>().store.session;
        session[0].frame.as_mut().unwrap().display = Some("gone".into());
    });
    let third = launch(cx);
    let third = bounds(cx, third);
    assert_eq!(third.size, size(px(1000.), px(700.)));
    let screen = cx.read(|cx| cx.primary_display().unwrap().bounds());
    assert_eq!(third.center(), screen.center());
}

/// Whether a window draws its sidebar, its preview pane and any Miller
/// columns.
fn panels(cx: &mut TestAppContext, h: AnyWindowHandle) -> [bool; 3] {
    let ws = cx.read(|cx| ui::workspace_of(h, cx)).expect("a workspace");
    let miller = ws.read_with(cx, |ws, cx| {
        let panes = ws.workspace().active_tab().panes();
        panes
            .iter()
            .any(|id| ws.pane(*id).unwrap().read(cx).miller_layers(cx) > 0)
    });
    cx.update_window(h, |_, w, _| {
        [
            w.try_find("sidebar").is_some(),
            w.try_find("preview-dock").is_some(),
            miller,
        ]
    })
    .unwrap()
}

/// #2372: every way of toggling the sidebar changes the window it is done in
/// and no other. A window opened later starts from the last choice.
#[gpui_kit::test]
fn the_sidebar_toggles_in_one_window_only(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |st| st.settings.show_sidebar = true);
    keys(cx, fx.handle, "ctrl-n");
    let (child, _) = new_window(cx, &[fx.handle]);
    settle(cx, child);
    let shown = |cx: &mut TestAppContext, h| panels(cx, h)[0];
    assert!(shown(cx, fx.handle) && shown(cx, child));

    run(cx, fx.handle, CommandId::ToggleSidebar);
    assert!(!shown(cx, fx.handle) && shown(cx, child), "the command");
    run(cx, child, CommandId::FocusFilesSidebar);
    assert!(!shown(cx, fx.handle) && !shown(cx, child), "Files Sidebar");
    run(cx, fx.handle, CommandId::ToggleSidebar);
    assert!(shown(cx, fx.handle) && !shown(cx, child));

    // Settings shows and changes its own window's.
    run(cx, child, CommandId::OpenSettings);
    cx.simulate_input(child, "show sidebar");
    settle(cx, child);
    cx.update_window(child, |_, w, cx| w.click("setting-toggle-show-sidebar", cx))
        .unwrap();
    settle(cx, child);
    assert!(
        shown(cx, fx.handle) && shown(cx, child),
        "the switch turned on"
    );
    // The first Escape clears the search.
    keys(cx, child, "escape");
    keys(cx, child, "escape");
    run(cx, child, CommandId::ToggleSidebar);
    assert!(shown(cx, fx.handle) && !shown(cx, child));

    keys(cx, fx.handle, "ctrl-n");
    let (third, _) = new_window(cx, &[fx.handle, child]);
    settle(cx, third);
    assert!(
        !shown(cx, third),
        "a new window starts from the last choice"
    );
    assert!(shown(cx, fx.handle));
}

/// #2371: a torn-off window has no sidebar, preview pane or Miller columns.
/// Its source and the settings keep theirs, and each toggle still works.
#[gpui_kit::test]
fn a_torn_off_window_starts_bare(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |st| {
        st.settings.show_sidebar = true;
        st.settings.show_preview_pane = true;
        st.settings.set_miller_layers(1);
    });
    run(cx, fx.handle, CommandId::NewTab);
    run(cx, fx.handle, CommandId::SplitRight);
    assert_eq!(panels(cx, fx.handle), [true; 3]);
    let settings = cx.read(|cx| AppState::get(cx).settings.clone());

    let (torn, torn_ws) = cx
        .update_window(fx.handle, |_, w, cx| {
            ui::tear_off_tab(fx.ws.clone(), 1, None, w, cx)
        })
        .unwrap()
        .expect("tear-off opened a new window");
    settle(cx, fx.handle);
    settle(cx, torn);
    assert_eq!(panels(cx, torn), [false; 3]);
    let panes = torn_ws.read_with(cx, |ws, _| ws.workspace().active_tab().panes().len());
    assert_eq!(panes, 2, "the split came across");
    assert_eq!(panels(cx, fx.handle), [true; 3], "the source keeps its own");
    assert!(cx.read(|cx| AppState::get(cx).settings == settings));

    run(cx, torn, CommandId::ToggleSidebar);
    assert_eq!(panels(cx, torn), [true, false, false]);
    run(cx, torn, CommandId::TogglePreviewPane);
    assert_eq!(panels(cx, torn), [true, true, false]);
    run(cx, torn, CommandId::ToggleMillerColumns);
    assert_eq!(panels(cx, torn), [true; 3]);

    // Any other new window opens with the settings' panels.
    keys(cx, fx.handle, "ctrl-n");
    let (plain, _) = new_window(cx, &[fx.handle, torn]);
    settle(cx, plain);
    assert_eq!(panels(cx, plain), [true; 3]);
}

/// #2387: Toggle Address Bar changes the active pane alone. The choice stays
/// with the pane when it is closed and reopened and across a restart, a split
/// of it starts with it, and Settings moves the panes that have none.
#[gpui_kit::test]
fn the_address_bar_toggles_in_one_pane_only(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let store = root.join("gpui-state.json");
    cx.executor().allow_parking();
    let launch = |cx: &mut TestAppContext| {
        let (handle, _) = cx
            .update(|cx| {
                let mut state = AppState::new(Some(store.clone()));
                state.settings.new_tab_home = false;
                state.blocking = BlockingPool::Executor;
                state.home = s(&root);
                state.watcher = Rc::new(ManualWatcher::default());
                state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
                ui::init(state, cx);
                cx.set_reduce_motion(true);
                ui::open_session_windows(None, cx)
            })
            .into_iter()
            .next()
            .unwrap();
        settle(cx, handle);
        handle
    };
    // Which halves of the window show an address bar.
    let bars = |cx: &mut TestAppContext, h: AnyWindowHandle| {
        cx.update_window(h, |_, w, _| {
            let middle = w.viewport_size().width / 2.;
            let mut halves = [false; 2];
            for bar in w.find_all("nav-bar") {
                halves[usize::from(bar.bounds().center().x > middle)] = true;
            }
            halves
        })
        .unwrap()
    };
    let win = launch(cx);
    // The panes' middle is the window's without the sidebar.
    run(cx, win, CommandId::ToggleSidebar);
    run(cx, win, CommandId::SplitRight);
    assert_eq!(bars(cx, win), [true, true]);

    run(cx, win, CommandId::ToggleAddressBar);
    assert_eq!(bars(cx, win), [true, false], "only the active pane's goes");
    assert!(cx.read(|cx| AppState::get(cx).settings.show_address_bar));

    let setting = |cx: &mut TestAppContext, on: bool| {
        cx.update(|cx| AppState::update_settings(cx, |s| s.show_address_bar = on));
        settle(cx, win);
    };
    setting(cx, false);
    assert_eq!(bars(cx, win), [false, false], "the other follows Settings");
    setting(cx, true);
    assert_eq!(bars(cx, win), [true, false]);

    run(cx, win, CommandId::ClosePane);
    keys(cx, win, "ctrl-shift-t");
    assert_eq!(bars(cx, win), [true, false], "a reopened pane keeps it");

    let _ = cx.update_window(win, |_, w, _| w.remove_window());
    cx.run_until_parked();
    let win = launch(cx);
    assert_eq!(bars(cx, win), [true, false], "a restart keeps it");

    let other = root.join("other");
    fs::create_dir(&other).unwrap();
    let ws = cx.read(|cx| ui::workspace_of(win, cx)).unwrap();
    navigate(cx, win, &ws, &other);
    assert_eq!(bars(cx, win), [true, false], "nor does another folder");
    run(cx, win, CommandId::SplitDown);
    assert_eq!(
        bars(cx, win),
        [true, true],
        "a split follows Settings rather than inheriting the active pane's override (#2648)"
    );
    run(cx, win, CommandId::ToggleAddressBar);
    assert_eq!(bars(cx, win), [true, false], "and the toggle hides it");
}

/// #2704: a folder opens in a new pane with the address bar and the Miller
/// columns of the last pane closed there, from the home screen, a split and
/// a new tab alike.
#[gpui_kit::test]
fn a_new_pane_shows_a_folder_as_the_last_one_closed_there_did(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |st| {
        st.settings.new_tab_home = true;
        st.settings.set_miller_layers(0);
    });
    let (h, ws) = (fx.handle, &fx.ws);
    let (alpha, beta) = (fx.root.join("alpha"), fx.root.join("beta"));
    let shown = |cx: &mut TestAppContext| {
        let pane = ws.read_with(cx, |ws, _| ws.active_pane());
        let layers = pane.read_with(cx, |p, cx| p.miller_layers(cx));
        let bars = cx.update_window(h, |_, w, _| w.find_all("nav-bar").len());
        (bars.unwrap(), layers)
    };
    let new_pane = |cx: &mut TestAppContext, folder: &Path| {
        run(cx, h, CommandId::SplitRight);
        navigate(cx, h, ws, folder);
    };
    new_pane(cx, &alpha);
    assert_eq!(shown(cx), (2, 0), "both panes follow Settings");
    run(cx, h, CommandId::ToggleAddressBar);
    run(cx, h, CommandId::MillerLayers2);
    run(cx, h, CommandId::ClosePane);

    new_pane(cx, &beta);
    assert_eq!(shown(cx), (2, 0), "another folder follows Settings");
    run(cx, h, CommandId::ClosePane);
    new_pane(cx, &alpha);
    assert_eq!(shown(cx), (1, 2), "as it was last");
    navigate(cx, h, ws, &beta);
    assert_eq!(shown(cx), (1, 2), "the pane keeps them as it moves on");
    run(cx, h, CommandId::ClosePane);

    // Without the home screen.
    cx.update(|cx| AppState::update_settings(cx, |s| s.new_tab_home = false));
    navigate(cx, h, ws, &alpha);
    assert_eq!(shown(cx), (1, 0), "an open pane is left as it is");
    run(cx, h, CommandId::SplitRight);
    assert_eq!(shown(cx), (1, 2));
    run(cx, h, CommandId::ToggleAddressBar);
    run(cx, h, CommandId::MillerLayers0);
    run(cx, h, CommandId::ClosePane);
    run(cx, h, CommandId::NewTab);
    assert_eq!(shown(cx), (1, 0), "back to Settings, and remembered so");
}

/// #2648: a new tab or split pane does not inherit a per-pane Miller columns
/// override from the active pane; it follows Settings instead.
#[gpui_kit::test]
fn new_tab_and_split_do_not_inherit_per_pane_miller_columns(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |st| {
        st.settings.new_tab_home = false;
        st.settings.set_miller_layers(0);
    });
    run(cx, fx.handle, CommandId::ToggleMillerColumns);
    assert!(panels(cx, fx.handle)[2], "active pane turned Miller on");

    run(cx, fx.handle, CommandId::NewTab);
    assert!(
        !panels(cx, fx.handle)[2],
        "new tab follows Settings (Miller off) instead of inheriting"
    );

    // Back to tab 0 where Miller is on, then split: the new pane has no Miller.
    run(cx, fx.handle, CommandId::CloseTab);
    assert!(panels(cx, fx.handle)[2]);
    run(cx, fx.handle, CommandId::SplitRight);
    let split_miller = fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).miller_layers(cx));
    assert_eq!(
        split_miller, 0,
        "split pane follows Settings (Miller off) instead of inheriting"
    );
}

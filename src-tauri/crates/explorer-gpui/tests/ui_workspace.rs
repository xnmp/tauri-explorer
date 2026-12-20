//! Headless UI tests for the GPUI shell: real filesystem (temp dirs), real
//! views, simulated input. Each test asserts the user-visible outcome — the
//! listing, the selection, files on disk — not intermediate view state.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::navigation::ViewMode;
use explorer_gpui::model::config_watch::ManualConfigWatcher;
use explorer_gpui::model::mutations::TransferMode;
use explorer_gpui::model::pane::PaneState;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::pane::{PaneEvent, ToastKind};
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Pixels, Point,
    ScrollDelta, SharedString, TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    watcher: ManualWatcher,
    launched: Arc<Mutex<Vec<PathBuf>>>,
}

fn s(p: &Path) -> String {
    common::wire(p)
}

/// root/{alpha/, beta/, notes.txt, zeta.md, .hidden}
fn fixture(cx: &mut TestAppContext) -> Fixture {
    fixture_with(cx, |_| {})
}

/// [`fixture`], with `configure` applied to the app state first.
fn fixture_with(cx: &mut TestAppContext, configure: impl FnOnce(&mut AppState)) -> Fixture {
    fixture_at(cx, None, configure)
}

/// [`fixture_with`], keeping its config files (`settings.json`,
/// `manual-hidden.json`, …) beside `store` when given.
fn fixture_at(
    cx: &mut TestAppContext,
    store: Option<PathBuf>,
    configure: impl FnOnce(&mut AppState),
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("alpha")).unwrap();
    fs::create_dir(root.join("beta")).unwrap();
    fs::write(root.join("notes.txt"), "notes").unwrap();
    fs::write(root.join("zeta.md"), "# zeta").unwrap();
    fs::write(root.join(".hidden"), "").unwrap();
    let start = s(&root);
    let watcher = ManualWatcher::default();
    let launched: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(store);
        // Deterministic: blocking work runs on the test scheduler.
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
        let log = launched.clone();
        state.launcher = Arc::new(move |p: &Path, _line: Option<u32>| {
            log.lock().unwrap().push(p.to_path_buf());
            Ok(())
        });
        configure(&mut state);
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
        launched,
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

/// Type-ahead selection, after letting any earlier type-ahead burst lapse.
fn select(cx: &mut TestAppContext, fx: &Fixture, prefix: &str) {
    cx.executor().advance_clock(Duration::from_secs(1));
    keys(
        cx,
        fx,
        &prefix
            .chars()
            .map(String::from)
            .collect::<Vec<_>>()
            .join(" "),
    );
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

fn with_window<R>(
    cx: &mut TestAppContext,
    fx: &Fixture,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    cx.update_window(fx.handle, |_, w, cx| f(w, cx)).unwrap()
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run::keys(id));
    settle(cx, fx);
}

fn pane<R>(cx: &mut TestAppContext, fx: &Fixture, f: impl FnOnce(&PaneState) -> R) -> R {
    fx.ws
        .read_with(cx, |ws, cx| f(&ws.active_pane().read(cx).state))
}

fn names(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    pane(cx, fx, |st| {
        (0..st.len())
            .map(|i| explorer_gpui::domain::paths::basename(&st.path_at(i)).to_string())
            .collect()
    })
}

fn selected(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let mut out: Vec<String> = pane(cx, fx, |st| {
        st.selected_entries()
            .into_iter()
            .map(|(p, _)| explorer_gpui::domain::paths::basename(&p).to_string())
            .collect()
    });
    out.sort();
    out
}

fn path(cx: &mut TestAppContext, fx: &Fixture) -> String {
    pane(cx, fx, |st| st.path().to_string())
}

fn entry_id(p: &Path) -> String {
    format!("entry-{}", s(p))
}

// ── Listing ────────────────────────────────────────────────────────────────

/// A batch reports each changed folder once, so moving many files out of
/// one folder cannot push the destination out of the kept window that the
/// Miller columns read (#598).
#[gpui_kit::test]
fn a_change_batch_keeps_every_folder_it_touched(cx: &mut TestAppContext) {
    let _fx = fixture(cx);
    let dest = "/dest".to_string();
    cx.update(|cx| {
        AppState::dirs_changed(
            cx,
            std::iter::once(dest.clone()).chain((0..400).map(|_| "/source".to_string())),
        )
    });
    let kept: Vec<String> = cx.read(|cx| {
        AppState::get(cx)
            .dir_changes
            .iter()
            .map(|(_, d)| d.clone())
            .collect()
    });
    assert!(kept.contains(&dest), "{} kept", kept.len());
    assert_eq!(kept.iter().filter(|d| *d == "/source").count(), 1);
}

#[gpui_kit::test]
fn lists_folders_first_and_hides_dotfiles(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    assert_eq!(names(cx, &fx), ["alpha", "beta", "notes.txt", "zeta.md"]);
    let found = with_window(cx, &fx, |w, _| {
        w.try_find(entry_id(&fx.root.join("alpha"))).is_some()
    });
    assert!(found, "rows are rendered, not just modelled");
}

#[gpui_kit::test]
fn toggle_hidden_shows_dotfiles_in_every_pane(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-h");
    assert!(names(cx, &fx).contains(&".hidden".to_string()));
    keys(cx, &fx, "ctrl-h");
    assert!(!names(cx, &fx).contains(&".hidden".to_string()));
}

#[gpui_kit::test]
fn all_three_view_modes_render_entries(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for (cmd, mode) in [
        (CommandId::ViewList, ViewMode::List),
        (CommandId::ViewTiles, ViewMode::Tiles),
        (CommandId::ViewDetails, ViewMode::Details),
    ] {
        run(cx, &fx, cmd);
        assert_eq!(pane(cx, &fx, |st| st.view), mode);
        let id = entry_id(&fx.root.join("notes.txt"));
        assert!(
            with_window(cx, &fx, |w, _| w.try_find(id.clone()).is_some()),
            "{mode:?} renders notes.txt"
        );
        // Clicking a rendered row selects it in every view.
        with_window(cx, &fx, |w, cx| w.click(id.clone(), cx));
        settle(cx, &fx);
        assert_eq!(selected(cx, &fx), ["notes.txt"], "{mode:?} click selects");
    }
}

#[gpui_kit::test]
fn watched_folder_refreshes_after_a_debounced_change(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("external.log"), "x").unwrap();
    assert_eq!(
        fx.watcher.changed(&fx.root),
        1,
        "the open folder is watched"
    );
    settle(cx, &fx);
    assert!(
        !names(cx, &fx).contains(&"external.log".to_string()),
        "debounce holds the rescan"
    );
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(names(cx, &fx).contains(&"external.log".to_string()));
    // Leaving the folder drops its watch.
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    assert_eq!(fx.watcher.changed(&fx.root), 0);
    assert_eq!(fx.watcher.changed(&fx.root.join("alpha")), 1);
}

/// A folder that keeps changing is rescanned at most once per 2 s, not
/// after every 150 ms burst (`820757a29`; WebView `refresh-manager.ts`).
#[gpui_kit::test]
fn a_busy_folder_is_rescanned_at_most_every_two_seconds(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("one.log"), "x").unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(names(cx, &fx).contains(&"one.log".to_string()));
    fs::write(fx.root.join("two.log"), "x").unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(
        !names(cx, &fx).contains(&"two.log".to_string()),
        "the second burst waits for the minimum interval"
    );
    cx.executor().advance_clock(Duration::from_millis(1800));
    settle(cx, &fx);
    assert!(names(cx, &fx).contains(&"two.log".to_string()));
}

/// A change during a rescan that is still listing is not lost: it leaves
/// one pending rescan, which runs after the first lands and the minimum
/// interval passes (`7abe389c5`; listings here take 1 s of fake time).
/// A folder is watched before it is read, as the WebView's
/// `resolve_observed_directory_for_pane` (`dir_listing.rs`; `pane-watch.ts`
/// holds what arrives meanwhile): a file made after the read but before
/// the listing lands is announced, and a rescan after it lists it (PV-a2
/// review round 2).
#[gpui_kit::test]
fn a_change_while_a_folder_is_first_read_is_picked_up(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    cx.update(|cx| cx.global_mut::<AppState>().listing_latency = Duration::from_millis(1000));
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    // alpha has been read and its listing is on its way.
    fs::write(alpha.join("late.log"), "x").unwrap();
    assert_eq!(
        fx.watcher.changed(&alpha),
        1,
        "alpha is watched while it is read"
    );
    // The debounce lapses while the first read is still landing: it waits.
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    cx.executor().advance_clock(Duration::from_millis(800));
    settle(cx, &fx);
    let first = names(cx, &fx);
    assert!(
        first.is_empty(),
        "the first read landed with what it read: {first:?}"
    );
    cx.executor().advance_clock(Duration::from_millis(1000));
    settle(cx, &fx);
    assert_eq!(names(cx, &fx), vec!["late.log".to_string()]);
}

/// A folder's watch registers on the blocking pool, never the UI thread
/// (as the WebView awaits `observe_directory`): while it hangs (a hung
/// NFS, sshfs or SMB mount) the window still answers, a navigation away
/// works, and the late registration is dropped when it lands (PV-a2
/// review round 3).
#[gpui_kit::test]
fn a_hung_watch_registration_leaves_the_window_working(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let (alpha, beta) = (fx.root.join("alpha"), fx.root.join("beta"));
    fs::write(beta.join("b.txt"), "b").unwrap();
    fx.watcher.stall(&alpha);
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    assert_eq!(pane(cx, &fx, |st| st.path().to_string()), s(&alpha));
    assert!(
        pane(cx, &fx, |st| st.is_loading()),
        "alpha waits for its watch"
    );
    // Back to the root, and into beta, while alpha's registration hangs.
    keys(cx, &fx, "ctrl-alt-left");
    assert_eq!(pane(cx, &fx, |st| st.path().to_string()), s(&fx.root));
    select(cx, &fx, "b");
    keys(cx, &fx, "enter");
    assert_eq!(names(cx, &fx), vec!["b.txt".to_string()]);
    assert_eq!(fx.watcher.live(&beta), 1, "beta is watched");
    fx.watcher.release(&alpha);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    assert_eq!(
        fx.watcher.live(&alpha),
        0,
        "the late registration is dropped"
    );
    assert_eq!(fx.watcher.live(&beta), 1);
    assert_eq!(names(cx, &fx), vec!["b.txt".to_string()]);
}

/// The folder is read once its watch has registered, so a file made while
/// the registration runs is listed.
#[gpui_kit::test]
fn a_file_made_while_the_watch_registers_is_listed(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    fx.watcher.stall(&alpha);
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    fs::write(alpha.join("early.log"), "x").unwrap();
    assert_eq!(fx.watcher.changed(&alpha), 0, "not registered yet");
    fx.watcher.release(&alpha);
    settle(cx, &fx);
    assert_eq!(names(cx, &fx), vec!["early.log".to_string()]);
    assert_eq!(fx.watcher.changed(&alpha), 1, "watched once registered");
}

/// A refused registration still lists the folder, and the next load of it
/// tries again.
#[gpui_kit::test]
fn a_refused_watch_is_tried_again_on_the_next_load(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    fs::write(alpha.join("a.txt"), "a").unwrap();
    fx.watcher.refuse(&alpha, true);
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    assert_eq!(names(cx, &fx), vec!["a.txt".to_string()]);
    assert_eq!(fx.watcher.live(&alpha), 0);
    fx.watcher.refuse(&alpha, false);
    keys(cx, &fx, "f5");
    assert_eq!(fx.watcher.live(&alpha), 1, "F5 registered it");
}

/// A folder that stays quiet while it is first read is read once
/// (`directory-listing-handoff.spec.ts`, "uses one foreground scan").
#[gpui_kit::test]
fn a_quiet_folder_is_read_once(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| cx.global_mut::<AppState>().listing_latency = Duration::from_millis(1000));
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    assert!(pane(cx, &fx, |st| st.is_loading()), "alpha is being read");
    cx.executor().advance_clock(Duration::from_millis(1000));
    settle(cx, &fx);
    for _ in 0..3 {
        assert!(
            !pane(cx, &fx, |st| st.is_loading()),
            "no second read follows"
        );
        cx.executor().advance_clock(Duration::from_millis(500));
        settle(cx, &fx);
    }
}

#[gpui_kit::test]
fn a_change_during_a_slow_rescan_is_picked_up_after_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| cx.global_mut::<AppState>().listing_latency = Duration::from_millis(1000));
    fs::write(fx.root.join("one.log"), "x").unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    // The rescan read the folder and is still returning its listing.
    fs::write(fx.root.join("two.log"), "x").unwrap();
    fx.watcher.changed(&fx.root);
    settle(cx, &fx);
    cx.executor().advance_clock(Duration::from_millis(1000));
    settle(cx, &fx);
    let listed = names(cx, &fx);
    assert!(
        listed.contains(&"one.log".to_string()) && !listed.contains(&"two.log".to_string()),
        "the first rescan landed with what it read: {listed:?}"
    );
    cx.executor().advance_clock(Duration::from_millis(1000));
    settle(cx, &fx);
    cx.executor().advance_clock(Duration::from_millis(1000));
    settle(cx, &fx);
    assert!(
        names(cx, &fx).contains(&"two.log".to_string()),
        "the pending rescan ran"
    );
}

/// The open folder vanishing (deleted from a terminal or the other pane)
/// moves the pane to its nearest existing ancestor instead of an error
/// screen (A:153, `ee3342076`, `c00b8fe66`).
#[gpui_kit::test]
fn a_deleted_open_folder_falls_back_to_its_nearest_existing_ancestor(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let deep = fx.root.join("alpha/deep/deeper");
    fs::create_dir_all(&deep).unwrap();
    keys(cx, &fx, "ctrl-l");
    type_text(cx, &fx, &s(&deep));
    press(cx, &fx, "enter");
    assert_eq!(path(cx, &fx), s(&deep));
    fs::remove_dir_all(fx.root.join("alpha")).unwrap();
    fx.watcher.changed(&deep);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert_eq!(path(cx, &fx), s(&fx.root));
    assert!(pane(cx, &fx, |st| st.error().is_none()), "no error screen");
    assert_eq!(names(cx, &fx), ["beta", "notes.txt", "zeta.md"]);
}

/// Back or Forward to a folder that no longer exists lands on its nearest
/// existing ancestor (`a49730bbe`).
#[gpui_kit::test]
fn history_to_a_deleted_folder_lands_on_its_nearest_ancestor(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "b");
    keys(cx, &fx, "enter");
    run(cx, &fx, CommandId::GoBack);
    assert_eq!(path(cx, &fx), s(&fx.root));
    fs::remove_dir(fx.root.join("beta")).unwrap();
    run(cx, &fx, CommandId::GoForward);
    assert_eq!(path(cx, &fx), s(&fx.root));
    assert!(pane(cx, &fx, |st| st.error().is_none()), "no error screen");
    assert_eq!(names(cx, &fx), ["alpha", "notes.txt", "zeta.md"]);
}

// ── Selection & keyboard navigation ───────────────────────────────────────

#[gpui_kit::test]
fn click_modifiers_toggle_and_extend_selection(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let (alpha, notes, zeta) = (
        entry_id(&fx.root.join("alpha")),
        entry_id(&fx.root.join("notes.txt")),
        entry_id(&fx.root.join("zeta.md")),
    );
    with_window(cx, &fx, |w, cx| w.click(alpha.clone(), cx));
    settle(cx, &fx);
    with_window(cx, &fx, |w, cx| {
        w.click_with_modifiers(zeta.clone(), gpui_kit::Modifiers::control(), cx)
    });
    settle(cx, &fx);
    assert_eq!(selected(cx, &fx), ["alpha", "zeta.md"]);
    with_window(cx, &fx, |w, cx| w.click(notes.clone(), cx));
    settle(cx, &fx);
    with_window(cx, &fx, |w, cx| {
        w.click_with_modifiers(alpha.clone(), gpui_kit::Modifiers::shift(), cx)
    });
    settle(cx, &fx);
    assert_eq!(selected(cx, &fx), ["alpha", "beta", "notes.txt"]);
    keys(cx, &fx, "escape");
    assert!(selected(cx, &fx).is_empty(), "Escape clears the selection");
    keys(cx, &fx, "ctrl-a");
    assert_eq!(selected(cx, &fx).len(), 4);
}

/// A:079: a second, slow click on a selected row does not start a rename
/// (slow-click-to-rename was removed): only F2 or the menu rename.
#[gpui_kit::test]
fn a_slow_second_click_on_a_selected_row_does_not_rename(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let notes = entry_id(&fx.root.join("notes.txt"));
    with_window(cx, &fx, |w, cx| w.click(notes.clone(), cx));
    settle(cx, &fx);
    assert_eq!(selected(cx, &fx), ["notes.txt"]);
    for _ in 0..2 {
        cx.executor().advance_clock(Duration::from_millis(1500));
        with_window(cx, &fx, |w, cx| w.click(notes.clone(), cx));
        settle(cx, &fx);
        cx.executor().advance_clock(Duration::from_secs(2));
        settle(cx, &fx);
    }
    assert!(pane(cx, &fx, |st| st.edit.is_none()), "no rename started");
    assert!(with_window(cx, &fx, |w, _| w
        .try_find("rename-editor")
        .is_none()));
    assert_eq!(selected(cx, &fx), ["notes.txt"]);
}

#[gpui_kit::test]
fn type_ahead_enter_and_up_round_trip(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "b");
    assert_eq!(selected(cx, &fx), ["beta"]);
    keys(cx, &fx, "enter");
    assert_eq!(path(cx, &fx), s(&fx.root.join("beta")));
    keys(cx, &fx, "ctrl-alt-up");
    assert_eq!(path(cx, &fx), s(&fx.root));
    assert_eq!(
        selected(cx, &fx),
        ["beta"],
        "Up re-selects the folder it came from"
    );
    keys(cx, &fx, "ctrl-alt-left");
    assert_eq!(
        path(cx, &fx),
        s(&fx.root.join("beta")),
        "Back returns to beta"
    );
    keys(cx, &fx, "ctrl-alt-right");
    assert_eq!(path(cx, &fx), s(&fx.root));
}

#[gpui_kit::test]
fn arrow_keys_move_the_cursor_and_yazi_keys_open_and_leave(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "down");
    let first = selected(cx, &fx);
    assert_eq!(first.len(), 1);
    keys(cx, &fx, "down");
    let second = selected(cx, &fx);
    assert_ne!(first, second, "Down advances");
    keys(cx, &fx, "ctrl-home");
    assert_eq!(selected(cx, &fx), ["alpha"]);
    keys(cx, &fx, "right");
    assert_eq!(
        path(cx, &fx),
        s(&fx.root.join("alpha")),
        "yazi Right opens a folder"
    );
    keys(cx, &fx, "left");
    assert_eq!(path(cx, &fx), s(&fx.root), "yazi Left goes to the parent");
}

/// `ffbe23a46`: Left leaves a folder even when it has no rows to move
/// between (the parent move comes before the empty-list early return).
#[gpui_kit::test]
fn left_leaves_an_empty_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = s(&fx.root.join("alpha"));
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&alpha, cx));
    settle(cx, &fx);
    assert!(names(cx, &fx).is_empty(), "alpha is empty");
    keys(cx, &fx, "left");
    assert_eq!(path(cx, &fx), s(&fx.root), "Left went up");
}

/// L:624: Ctrl+End and Ctrl+Home select the last and first entry and
/// scroll the virtual list to them, in every view.
#[gpui_kit::test]
fn ctrl_home_and_end_select_and_reveal_the_edge_entries(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let many = fx.root.join("many");
    fs::create_dir(&many).unwrap();
    for i in 0..400 {
        fs::write(many.join(format!("f{i:03}.txt")), "").unwrap();
    }
    let dir = s(&many);
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&dir, cx));
    settle(cx, &fx);
    let drawn = |cx: &mut TestAppContext, name: &str| {
        let id = entry_id(&many.join(name));
        with_window(cx, &fx, |w, cx| {
            w.render_frame(cx);
            w.try_find(id).is_some()
        })
    };
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        run(cx, &fx, view);
        keys(cx, &fx, "ctrl-home");
        keys(cx, &fx, "ctrl-end");
        assert_eq!(selected(cx, &fx), ["f399.txt"], "{view:?}");
        assert!(drawn(cx, "f399.txt"), "{view:?}: Ctrl+End reveals it");
        assert!(
            !drawn(cx, "f000.txt"),
            "{view:?}: scrolled away from the top"
        );
        keys(cx, &fx, "ctrl-home");
        assert_eq!(selected(cx, &fx), ["f000.txt"], "{view:?}");
        assert!(drawn(cx, "f000.txt"), "{view:?}: Ctrl+Home reveals it");
    }
}

/// `218f24210`: a type-ahead match far down the folder is scrolled into
/// view in every view, as a cursor key's would be.
#[gpui_kit::test]
fn a_type_ahead_match_below_the_fold_is_revealed(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let many = fx.root.join("many");
    fs::create_dir(&many).unwrap();
    for i in 0..400 {
        fs::write(many.join(format!("f{i:03}.txt")), "").unwrap();
    }
    fs::write(many.join("zz-last.txt"), "").unwrap();
    let dir = s(&many);
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&dir, cx));
    settle(cx, &fx);
    let drawn = |cx: &mut TestAppContext, name: &str| {
        let id = entry_id(&many.join(name));
        with_window(cx, &fx, |w, cx| {
            w.render_frame(cx);
            w.try_find(id).is_some()
        })
    };
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        run(cx, &fx, view);
        keys(cx, &fx, "ctrl-home");
        assert!(!drawn(cx, "zz-last.txt"), "{view:?}: below the fold");
        select(cx, &fx, "zz");
        assert_eq!(selected(cx, &fx), ["zz-last.txt"], "{view:?}");
        assert!(drawn(cx, "zz-last.txt"), "{view:?}: the match is revealed");
    }
}

/// `ed8b42f8e`: after navigating from the address bar or a breadcrumb the
/// arrow keys work at once: the list has the keyboard again.
#[gpui_kit::test]
fn arrows_work_right_after_navigating_from_the_address_bar_or_a_crumb(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("beta/one.txt"), "").unwrap();
    fs::write(fx.root.join("beta/two.txt"), "").unwrap();
    keys(cx, &fx, "ctrl-l");
    type_text(cx, &fx, &s(&fx.root.join("beta")));
    press(cx, &fx, "enter");
    assert_eq!(path(cx, &fx), s(&fx.root.join("beta")));
    keys(cx, &fx, "ctrl-end");
    assert_eq!(selected(cx, &fx), ["two.txt"], "keys reach the new folder");
    keys(cx, &fx, "up");
    assert_eq!(selected(cx, &fx), ["one.txt"], "and so do arrows");

    with_window(cx, &fx, |w, cx| w.click("crumb-anchor", cx));
    settle(cx, &fx);
    assert_eq!(path(cx, &fx), s(&fx.root), "the crumb opened home");
    keys(cx, &fx, "ctrl-end");
    assert_eq!(selected(cx, &fx), ["zeta.md"], "keys reach the list");
}

/// L:1730, `31fa14a9f`: a bound Ctrl chord works from a focused text field
/// (Ctrl+T from the address bar and the filter opens a tab), while the
/// field keeps its plain keys (`the_filter_and_address_bars_keep_…`).
#[gpui_kit::test]
fn window_chords_work_from_the_address_and_filter_fields(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-l");
    assert!(fx.ws.read_with(cx, |ws, cx| ws.address_field(cx).is_some()));
    keys(cx, &fx, "ctrl-t");
    assert_eq!(tab_count(cx, &fx), 2, "Ctrl+T from the address bar");
    keys(cx, &fx, "ctrl-f");
    assert!(fx.ws.read_with(cx, |ws, cx| ws.filter_field(cx).is_some()));
    keys(cx, &fx, "ctrl-t");
    assert_eq!(tab_count(cx, &fx), 3, "Ctrl+T from the filter");
}

/// A:091, `e925fe206`: the key after a chord prefix never starts a
/// type-ahead: Alt+M then Z (no chord) is swallowed, not a jump to zeta.md.
#[gpui_kit::test]
fn a_chord_suffix_never_type_aheads(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "b");
    assert_eq!(selected(cx, &fx), ["beta"]);
    cx.executor().advance_clock(Duration::from_secs(1));
    keys(cx, &fx, "alt-m z");
    assert_eq!(selected(cx, &fx), ["beta"], "Z was the chord's");
    cx.executor().advance_clock(Duration::from_secs(1));
    keys(cx, &fx, "alt-m n");
    assert_eq!(selected(cx, &fx), ["beta"], "N was the chord's");
    keys(cx, &fx, "n");
    assert_eq!(selected(cx, &fx), ["notes.txt"], "type-ahead still works");
}

/// `a3d087e8d`, `29091632a`: keys typed into the inline rename box are
/// the box's: no type-ahead moves the list's selection meanwhile.
#[gpui_kit::test]
fn typing_in_the_rename_box_does_not_type_ahead(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "f2");
    cx.executor().advance_clock(Duration::from_secs(1));
    keys(cx, &fx, "b e t");
    assert_eq!(selected(cx, &fx), ["notes.txt"], "the list did not move");
    let draft = fx
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).edit_draft(cx));
    assert_eq!(draft.as_deref(), Some("bet.txt"), "the box got the keys");
    press(cx, &fx, "enter");
    assert!(fx.root.join("bet.txt").is_file());
    assert!(fx.root.join("beta").is_dir(), "beta untouched");
}

/// A:152: keys pressed while a dialog is open never reach file commands.
/// Enter confirms the dialog only: the selected folder is not also opened
/// (the leak navigated into it), and F2 / Ctrl+Shift+N / Ctrl+A act on
/// nothing behind the dialog.
#[gpui_kit::test]
fn keys_in_a_dialog_never_reach_the_file_commands(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.executor().allow_parking();
    select(cx, &fx, "a");
    assert_eq!(selected(cx, &fx), ["alpha"]);
    keys(cx, &fx, "shift-delete");
    assert!(with_window(cx, &fx, |w, cx| {
        explorer_gpui::ui::modal::is_open(w, cx)
    }));
    keys(cx, &fx, "f2 ctrl-shift-n ctrl-a");
    assert!(
        pane(cx, &fx, |st| st.edit.is_none()),
        "no rename or create behind the dialog"
    );
    assert_eq!(selected(cx, &fx), ["alpha"], "Ctrl+A did not select all");
    press(cx, &fx, "enter");
    wait_for(cx, &fx, "the delete", |_, fx| {
        !fx.root.join("alpha").exists()
    });
    assert_eq!(path(cx, &fx), s(&fx.root), "Enter did not also open alpha");
}

// ── File operations ────────────────────────────────────────────────────────

#[gpui_kit::test]
fn enter_on_a_file_launches_it_and_records_frecency(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "no");
    keys(cx, &fx, "enter");
    assert_eq!(*fx.launched.lock().unwrap(), [fx.root.join("notes.txt")]);
    assert_eq!(path(cx, &fx), s(&fx.root), "files do not navigate");
    let id = entry_id(&fx.root.join("zeta.md"));
    with_window(cx, &fx, |w, cx| w.double_click(id.clone(), cx));
    settle(cx, &fx);
    assert_eq!(
        fx.launched.lock().unwrap().last(),
        Some(&fx.root.join("zeta.md")),
        "double-click opens"
    );
}

#[gpui_kit::test]
fn f2_renames_selecting_only_the_stem(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    assert_eq!(selected(cx, &fx), ["notes.txt"]);
    keys(cx, &fx, "f2");
    type_text(cx, &fx, "renamed");
    press(cx, &fx, "enter");
    assert!(
        fx.root.join("renamed.txt").exists(),
        "typing replaced only the stem"
    );
    assert!(!fx.root.join("notes.txt").exists());
    assert_eq!(selected(cx, &fx), ["renamed.txt"]);
}

#[gpui_kit::test]
fn rename_escape_cancels_and_invalid_names_are_rejected(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "f2");
    type_text(cx, &fx, "other");
    press(cx, &fx, "escape");
    assert!(
        fx.root.join("notes.txt").exists(),
        "Escape leaves the file alone"
    );
    keys(cx, &fx, "f2");
    type_text(cx, &fx, "a/b");
    press(cx, &fx, "enter");
    assert!(fx.root.join("notes.txt").exists(), "a separator is refused");
    let err = pane(cx, &fx, |st| {
        st.edit.as_ref().and_then(|e| e.error().map(str::to_string))
    });
    assert_eq!(
        err.as_deref(),
        Some("Name cannot contain path separators: a/b.txt")
    );
}

#[gpui_kit::test]
fn new_folder_and_new_file_shortcuts_create_on_enter(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-n");
    assert!(with_window(cx, &fx, |w, _| w
        .try_find("create-row")
        .is_some()));
    press(cx, &fx, "enter");
    assert!(fx.root.join("New folder").is_dir());
    assert_eq!(selected(cx, &fx), ["New folder"]);
    keys(cx, &fx, "ctrl-shift-n");
    type_text(cx, &fx, "projects");
    press(cx, &fx, "enter");
    assert!(fx.root.join("projects").is_dir());
    keys(cx, &fx, "ctrl-alt-n");
    type_text(cx, &fx, "todo.md");
    press(cx, &fx, "enter");
    assert!(fx.root.join("todo.md").is_file());
}

/// Rename and create touch the disk on the background executor, never in
/// the key handler: on a stalled network mount the UI thread must stay
/// free (A:098, `bf6f667d0`). The press returns before the disk changes;
/// the executor then completes it.
#[gpui_kit::test]
fn rename_and_create_run_off_the_ui_thread(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "f2");
    type_text(cx, &fx, "renamed");
    cx.update_window(fx.handle, |_, w, cx| w.press("enter", cx))
        .unwrap();
    assert!(
        fx.root.join("notes.txt").exists(),
        "the key handler did not rename on the UI thread"
    );
    settle(cx, &fx);
    assert!(fx.root.join("renamed.txt").exists());
    assert_eq!(selected(cx, &fx), ["renamed.txt"]);

    keys(cx, &fx, "ctrl-shift-n");
    type_text(cx, &fx, "made");
    cx.update_window(fx.handle, |_, w, cx| w.press("enter", cx))
        .unwrap();
    assert!(
        !fx.root.join("made").exists(),
        "the key handler did not create on the UI thread"
    );
    settle(cx, &fx);
    assert!(fx.root.join("made").is_dir());
    assert_eq!(selected(cx, &fx), ["made"]);

    // A failure arrives later too, and keeps the editor open with the error.
    keys(cx, &fx, "ctrl-shift-n");
    type_text(cx, &fx, "alpha");
    press(cx, &fx, "enter");
    let err = pane(cx, &fx, |st| {
        st.edit.as_ref().and_then(|e| e.error().map(str::to_string))
    });
    assert!(
        err.is_some_and(|e| e.contains("already exists")),
        "an existing name reports in the editor"
    );
}

#[gpui_kit::test]
fn permanent_delete_asks_first_and_escape_cancels(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // The delete runs on the platform's runtime and wakes this test from it.
    cx.executor().allow_parking();
    select(cx, &fx, "z");
    keys(cx, &fx, "shift-delete");
    assert!(
        with_window(cx, &fx, |w, cx| explorer_gpui::ui::modal::is_open(w, cx)),
        "confirmation dialog shown"
    );
    press(cx, &fx, "escape");
    assert!(fx.root.join("zeta.md").exists());
    keys(cx, &fx, "shift-delete");
    press(cx, &fx, "enter");
    wait_for(cx, &fx, "the delete", |cx, fx| {
        names(cx, fx) == ["alpha", "beta", "notes.txt"]
    });
    assert!(!fx.root.join("zeta.md").exists());
}

/// Settles until `done` holds, for up to 10 s of real time: deletes run on
/// the platform's runtime, off GPUI's test scheduler (the test must call
/// `allow_parking` before starting one).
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

/// Dropping entries moves them; holding the copy modifier (Ctrl, Alt on
/// macOS) copies instead, for drops on a folder row (A:143).
#[gpui_kit::test]
fn dragging_onto_a_folder_moves_and_the_copy_modifier_copies(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let copy_modifier = if cfg!(target_os = "macos") {
        gpui_kit::Modifiers::alt()
    } else {
        gpui_kit::Modifiers::control()
    };
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_modifiers_change(copy_modifier);
    let (notes, alpha) = (
        entry_id(&fx.root.join("notes.txt")),
        entry_id(&fx.root.join("alpha")),
    );
    with_window(cx, &fx, |w, cx| w.drag_to(notes.clone(), alpha.clone(), cx));
    settle(cx, &fx);
    assert!(fx.root.join("alpha/notes.txt").is_file(), "copied in");
    assert!(
        fx.root.join("notes.txt").is_file(),
        "the copy modifier keeps the source"
    );

    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_modifiers_change(gpui_kit::Modifiers::none());
    let zeta = entry_id(&fx.root.join("zeta.md"));
    with_window(cx, &fx, |w, cx| w.drag_to(zeta.clone(), alpha.clone(), cx));
    settle(cx, &fx);
    assert!(fx.root.join("alpha/zeta.md").is_file(), "moved in");
    assert!(!fx.root.join("zeta.md").exists(), "a plain drop moves");
}

#[gpui_kit::test]
fn copy_paste_duplicates_in_place_and_into_folders(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-c");
    keys(cx, &fx, "ctrl-v");
    assert_eq!(
        fs::read_to_string(fx.root.join("notes - Copy.txt")).unwrap(),
        "notes"
    );
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    keys(cx, &fx, "ctrl-v");
    assert!(fx.root.join("alpha/notes.txt").is_file());
    assert_eq!(
        selected(cx, &fx),
        ["notes.txt"],
        "pasted items are selected"
    );
}

#[gpui_kit::test]
fn cut_paste_moves_and_conflicts_prompt(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("alpha/notes.txt"), "old").unwrap();
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-x");
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    keys(cx, &fx, "ctrl-v");
    assert!(
        with_window(cx, &fx, |w, cx| explorer_gpui::ui::modal::is_open(w, cx)),
        "conflict dialog shown"
    );
    // Both sides are described, so Replace is not a blind choice (A:118).
    let shown: Vec<String> = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .map(|t| t.text().to_string())
            .collect()
    });
    for want in ["Source", "5 bytes", "Existing", "3 bytes", "now"] {
        assert!(shown.iter().any(|t| t == want), "{want} in {shown:?}");
    }
    with_window(cx, &fx, |w, cx| w.click("conflict-replace", cx));
    settle(cx, &fx);
    assert_eq!(
        fs::read_to_string(fx.root.join("alpha/notes.txt")).unwrap(),
        "notes"
    );
    assert!(!fx.root.join("notes.txt").exists(), "cut moves the source");
}

#[gpui_kit::test]
fn a_partial_cut_paste_returns_the_cut_and_dismissing_the_prompt_cancels(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("alpha/notes.txt"), "old").unwrap();
    select(cx, &fx, "n");
    with_window(cx, &fx, |w, cx| {
        w.click_with_modifiers(
            entry_id(&fx.root.join("zeta.md")),
            gpui_kit::Modifiers::control(),
            cx,
        )
    });
    settle(cx, &fx);
    keys(cx, &fx, "ctrl-x");
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    keys(cx, &fx, "ctrl-v");
    with_window(cx, &fx, |w, cx| w.click("conflict-skip", cx));
    settle(cx, &fx);
    assert!(
        fx.root.join("alpha/zeta.md").exists(),
        "the clear item moved"
    );
    assert_eq!(
        fs::read_to_string(fx.root.join("alpha/notes.txt")).unwrap(),
        "old",
        "the skipped one did not"
    );
    // The Cut was not consumed: its lease returned, so it can be pasted
    // again, and the item left behind still shows as cut.
    assert!(is_cut(cx, &fx.root.join("notes.txt")), "returned");

    // Paste again: the prompt returns for the remaining item, and Esc
    // cancels it without touching either file or the clipboard.
    keys(cx, &fx, "ctrl-v");
    assert!(with_window(cx, &fx, |w, cx| {
        explorer_gpui::ui::modal::is_open(w, cx)
    }));
    keys(cx, &fx, "escape");
    settle(cx, &fx);
    assert!(!with_window(cx, &fx, |w, cx| {
        explorer_gpui::ui::modal::is_open(w, cx)
    }));
    assert_eq!(
        fs::read_to_string(fx.root.join("notes.txt")).unwrap(),
        "notes"
    );
    assert_eq!(
        fs::read_to_string(fx.root.join("alpha/notes.txt")).unwrap(),
        "old"
    );
    assert!(is_cut(cx, &fx.root.join("notes.txt")), "still cut");

    // And the next paste still asks, so the transfer was not left half-open.
    keys(cx, &fx, "ctrl-v");
    with_window(cx, &fx, |w, cx| w.click("conflict-replace", cx));
    settle(cx, &fx);
    assert_eq!(
        fs::read_to_string(fx.root.join("alpha/notes.txt")).unwrap(),
        "notes"
    );
    assert!(
        cx.read(|cx| AppState::get(cx).clipboard.content().is_none()),
        "a complete move consumes the Cut"
    );
}

fn is_cut(cx: &mut TestAppContext, path: &Path) -> bool {
    cx.read(|cx| AppState::get(cx).clipboard.is_cut(&s(path)))
}

#[gpui_kit::test]
fn overlapping_transfers_run_one_at_a_time(cx: &mut TestAppContext) {
    // Two pastes into one folder, both conflicting on notes.txt. The second
    // must wait and plan against what the first leaves, so the user's
    // answers always describe the folder as it is.
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    fs::write(alpha.join("notes.txt"), "old").unwrap();
    fs::write(fx.root.join("beta/notes.txt"), "B's only copy").unwrap();
    let start = |cx: &mut TestAppContext, source: PathBuf, mode| {
        let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane().clone());
        let dest = alpha.clone();
        cx.update_window(fx.handle, |_, w, cx| {
            pane.update(cx, |p, cx| p.transfer(vec![source], dest, mode, w, cx))
        })
        .unwrap();
    };
    start(cx, fx.root.join("notes.txt"), TransferMode::Copy);
    settle(cx, &fx);
    start(cx, fx.root.join("beta/notes.txt"), TransferMode::Move);
    settle(cx, &fx);
    assert_eq!(fs::read_to_string(alpha.join("notes.txt")).unwrap(), "old");

    with_window(cx, &fx, |w, cx| w.click("conflict-replace", cx));
    settle(cx, &fx);
    assert_eq!(
        fs::read_to_string(alpha.join("notes.txt")).unwrap(),
        "notes",
        "the first paste replaced the old file"
    );
    assert!(
        with_window(cx, &fx, |w, cx| explorer_gpui::ui::modal::is_open(w, cx)),
        "the second paste now asks about the first one's result"
    );
    with_window(cx, &fx, |w, cx| w.click("conflict-skip", cx));
    settle(cx, &fx);
    assert_eq!(
        fs::read_to_string(alpha.join("notes.txt")).unwrap(),
        "notes"
    );
    assert_eq!(
        fs::read_to_string(fx.root.join("beta/notes.txt")).unwrap(),
        "B's only copy"
    );
}

#[gpui_kit::test]
fn context_menu_copy_path_writes_the_clipboard(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let id = entry_id(&fx.root.join("notes.txt"));
    with_window(cx, &fx, |w, cx| w.right_click(id.clone(), cx));
    settle(cx, &fx);
    assert!(
        with_window(cx, &fx, |w, _| w.try_find("popup-menu").is_some()),
        "menu opened"
    );
    assert_eq!(
        selected(cx, &fx),
        ["notes.txt"],
        "right-click selects the row"
    );
    // Open, Open with…, ─, Cut, Copy, Copy Path
    with_window(cx, &fx, |w, cx| w.within("popup-menu").click(5usize, cx));
    settle(cx, &fx);
    let text = cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(
        text.as_deref(),
        Some(s(&fx.root.join("notes.txt")).as_str())
    );
}

/// KIT-C1-R2: Shift+F10 opens the file list's menu where WebKit opens the
/// keyboard menu for the focused element (`EventHandler::
/// sendContextMenuEventForKey`: its box's left edge, 1px above its
/// bottom), the cursor row being the WebView's focused `.entry-item`, in
/// every view, as the Recycle Bin's does (KIT-B-R3). GTK binds its
/// `popup-menu` keyboard signal, which WebKitGTK turns into that event, to
/// the Menu key as well (PIX-4(q): the parity scenes press it, since
/// Shift+F10 opens nothing in the harness's WebKitGTK).
#[gpui_kit::test]
fn shift_f10_opens_at_webkits_keyboard_anchor_for_the_cursor_row(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for cmd in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        for key in ["shift-f10", "menu"] {
            run(cx, &fx, cmd);
            select(cx, &fx, "no");
            let row = find_bounds(cx, &fx, entry_id(&fx.root.join("notes.txt")));
            keys(cx, &fx, key);
            let menu = find_bounds(cx, &fx, "popup-menu");
            assert!(
                near(menu.left(), row.left(), 1.0) && near(menu.top(), row.bottom() - px(1.), 1.0),
                "{cmd:?} {key}: the menu's corner {:?} is the row's anchor ({row:?})",
                menu.origin
            );
            press(cx, &fx, "escape");
        }
    }
}

#[gpui_kit::test]
fn shift_f10_opens_the_menu_under_the_cursor_row_and_the_keyboard_drives_it(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    select(cx, &fx, "no");
    let row = find_bounds(cx, &fx, entry_id(&fx.root.join("notes.txt")));
    keys(cx, &fx, "shift-f10");
    let menu = find_bounds(cx, &fx, "popup-menu");
    assert!(
        near(menu.top(), row.bottom(), 1.0)
            && menu.left() >= row.left()
            && menu.left() < row.right(),
        "opens under the selected row, not the pane corner: {menu:?} vs {row:?}"
    );
    // The first item is lit: Down passes Open with… and skips the
    // separator, so four steps reach Copy Path. Open with… is disabled off
    // Linux, which Down skips too: three steps there.
    for _ in 0..if cfg!(target_os = "linux") { 4 } else { 3 } {
        keys(cx, &fx, "down");
    }
    press(cx, &fx, "enter");
    assert!(
        with_window(cx, &fx, |w, _| w.try_find("popup-menu").is_none()),
        "running an item closes the menu"
    );
    let text = cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(
        text.as_deref(),
        Some(s(&fx.root.join("notes.txt")).as_str())
    );
    // Escape closes without running anything and hands keys back to the list.
    keys(cx, &fx, "shift-f10");
    press(cx, &fx, "escape");
    assert!(with_window(cx, &fx, |w, _| w
        .try_find("popup-menu")
        .is_none()));
    keys(cx, &fx, "up");
    assert_eq!(
        selected(cx, &fx),
        ["beta"],
        "the list has the keyboard again"
    );
}

/// `audit-frontend-batch.spec.ts` "context menu hints follow rebound and
/// unbound commands": the menu reads each hint from the live keymap, so a
/// rebound Copy shows its new key, an unbound Cut shows none, and Rename
/// keeps its default.
#[gpui_kit::test]
fn context_menu_hints_follow_rebound_and_unbound_commands(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |state| {
        state
            .store
            .keybindings
            .insert("edit.copy".into(), Some("Ctrl+Shift+Y".into()));
        state.store.keybindings.insert("edit.cut".into(), None);
    });
    let id = entry_id(&fx.root.join("notes.txt"));
    with_window(cx, &fx, |w, cx| w.right_click(id.clone(), cx));
    settle(cx, &fx);
    let texts = texts_in(cx, &fx, "popup-menu");
    let after = |label: &str| {
        let at = texts.iter().position(|t| t == label).expect(label);
        texts.get(at + 1).cloned().unwrap_or_default()
    };
    assert_eq!(after("Copy"), "Ctrl+Shift+Y", "{texts:?}");
    assert_eq!(after("Rename"), "F2", "{texts:?}");
    assert!(
        !texts.iter().any(|t| t == "Ctrl+X"),
        "an unbound Cut shows no hint: {texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t == "Ctrl+C"),
        "the old Copy key is gone: {texts:?}"
    );
}

#[gpui_kit::test]
fn the_file_menu_matches_the_webview_geometry(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let id = entry_id(&fx.root.join("notes.txt"));
    let row = find_bounds(cx, &fx, id.clone());
    with_window(cx, &fx, |w, cx| w.right_click(id.clone(), cx));
    settle(cx, &fx);
    let menu = find_bounds(cx, &fx, "popup-menu");
    assert!(menu.size.width >= px(220.), "220px minimum: {menu:?}");
    assert!(
        near(menu.left(), row.center().x, 1.0) && near(menu.top(), row.center().y, 1.0),
        "a pointer menu opens at the pointer: {menu:?}, row {row:?}"
    );
    // Open, Open with…, ─, Cut, Copy, Copy Path, ─, Rename, Delete, Hide,
    // ─, Compress to ZIP, Create Symlink.
    let rows = [0usize, 1, 3, 4, 5, 7, 8, 9, 11, 12];
    let items: Vec<Bounds<Pixels>> = with_window(cx, &fx, |w, _| {
        rows.into_iter()
            .map(|i| w.within("popup-menu").find(i).bounds())
            .collect()
    });
    // Every row leads with its 16px glyph, in one column, 14px in.
    let icons: Vec<Bounds<Pixels>> = with_window(cx, &fx, |w, _| {
        rows.into_iter()
            .map(|i| w.within("popup-menu").find(("menu-icon", i)).bounds())
            .collect()
    });
    for (icon, item) in icons.iter().zip(&items) {
        assert_eq!(icon.size, size(px(16.), px(16.)), "{icon:?}");
        assert!(
            near(icon.left(), item.left() + px(14.), 0.5),
            "{icon:?} in {item:?}"
        );
        assert!(
            near(icon.center().y, item.center().y, 0.5),
            "centred: {icon:?}"
        );
    }
    for item in &items {
        assert!(
            near(item.size.height, px(34.), 0.5),
            "9px padding around the 16px glyph (a button's normal line height): {item:?}"
        );
        assert!(
            near(item.left(), menu.left() + px(7.), 0.5)
                && near(item.right(), menu.right() - px(7.), 0.5),
            "items span the menu inside its 6px padding and 1px stroke: {item:?} in {menu:?}"
        );
    }
    let texts = texts_in(cx, &fx, "popup-menu");
    for label in [
        "Open with\u{2026}",
        "Hide",
        "Compress to ZIP",
        "Create Symlink",
    ] {
        assert!(texts.iter().any(|t| t == label), "{label} shown: {texts:?}");
    }
    for (label, hint) in [("Cut", "Ctrl+X"), ("Rename", "F2"), ("Delete", "Del")] {
        let at = texts.iter().position(|t| t == label).expect(label);
        assert_eq!(
            texts.get(at + 1).map(String::as_str),
            Some(hint),
            "{texts:?}"
        );
    }
}

/// `ContextMenu.svelte` focuses its first enabled item however it opened;
/// `.menu-item:focus-visible` draws the 2px ring only when that focus is
/// visible: from the keyboard, or from the pointer after the keyboard put
/// the row's ring up (WebKit's script focus after a key press). A hover
/// lights the row's fill and moves no focus.
#[gpui_kit::test]
fn the_menu_focuses_open_and_rings_it_as_the_webview_does(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let id = entry_id(&fx.root.join("notes.txt"));
    let ring_on = |cx: &mut TestAppContext| -> Option<Bounds<Pixels>> {
        with_window(cx, &fx, |w, _| {
            w.try_find("menu-focus-ring").map(|e| e.bounds())
        })
    };
    let first_item = |cx: &mut TestAppContext| -> Bounds<Pixels> {
        with_window(cx, &fx, |w, _| w.within("popup-menu").find(0usize).bounds())
    };
    // From the keyboard: the ring, on Open.
    select(cx, &fx, "no");
    keys(cx, &fx, "shift-f10");
    assert_eq!(ring_on(cx), Some(first_item(cx)), "Shift+F10 rings Open");
    press(cx, &fx, "escape");

    // From the pointer on the row the keyboard focused: the same ring.
    with_window(cx, &fx, |w, cx| w.right_click(id.clone(), cx));
    settle(cx, &fx);
    assert_eq!(ring_on(cx), Some(first_item(cx)), "after type-ahead");
    // A hover moves no focus.
    with_window(cx, &fx, |w, cx| w.within("popup-menu").hover(4usize, cx));
    settle(cx, &fx);
    assert_eq!(ring_on(cx), Some(first_item(cx)), "hover leaves focus");
    press(cx, &fx, "escape");

    // After a click, a right-click focuses Open without the ring; Down
    // shows it on the next item (Open with…; off Linux that is disabled
    // and Down skips it and the separator after it, to item 3).
    with_window(cx, &fx, |w, cx| w.click(id.clone(), cx));
    settle(cx, &fx);
    with_window(cx, &fx, |w, cx| w.right_click(id.clone(), cx));
    settle(cx, &fx);
    assert!(ring_on(cx).is_none(), "no visible focus after a click");
    keys(cx, &fx, "down");
    assert_eq!(selected(cx, &fx), ["notes.txt"], "the menu has the keys");
    let next = if cfg!(target_os = "linux") { 1usize } else { 3 };
    let second = with_window(cx, &fx, |w, _| w.within("popup-menu").find(next).bounds());
    assert_eq!(ring_on(cx), Some(second), "Down moves from Open");
}

/// `fixedMenuPosition(..., 12)`: a menu that would overflow the window is
/// clamped 12px inside its edge (the parity capture: the WebView's menu
/// ends 12px above the window's bottom; GPUI's `anchored` kept 8px plus the
/// frame's client inset, even when the window is tiled).
#[gpui_kit::test]
fn a_menu_near_the_bottom_is_clamped_twelve_pixels_inside_the_window(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.simulate_window_resize(fx.handle, size(px(1200.), px(560.)));
    settle(cx, &fx);
    let id = entry_id(&fx.root.join("notes.txt"));
    with_window(cx, &fx, |w, cx| w.right_click(id.clone(), cx));
    settle(cx, &fx);
    let menu = find_bounds(cx, &fx, "popup-menu");
    let window = cx
        .update_window(fx.handle, |_, w, _| w.viewport_size())
        .unwrap();
    assert!(
        near(menu.bottom(), window.height - px(12.), 0.5),
        "bottom {:?} in a {:?}-high window",
        menu.bottom(),
        window.height
    );
}

/// Items whose feature is not ported are shown disabled: a click runs
/// nothing and leaves the menu open.
#[gpui_kit::test]
fn an_unported_menu_item_is_inert(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let id = entry_id(&fx.root.join("notes.txt"));
    with_window(cx, &fx, |w, cx| w.right_click(id.clone(), cx));
    settle(cx, &fx);
    // AI ›.
    with_window(cx, &fx, |w, cx| w.within("popup-menu").click(14usize, cx));
    settle(cx, &fx);
    assert!(
        with_window(cx, &fx, |w, _| w.try_find("popup-menu").is_some()),
        "the menu stays open"
    );
    assert!(fx.root.join("notes.txt").exists());
    assert_eq!(selected(cx, &fx), ["notes.txt"]);
}

/// Right-clicks `name` and clicks menu item `index`.
fn menu_item(cx: &mut TestAppContext, fx: &Fixture, name: &str, index: usize) {
    let id = entry_id(&fx.root.join(name));
    with_window(cx, fx, |w, cx| w.right_click(id.clone(), cx));
    settle(cx, fx);
    with_window(cx, fx, |w, cx| w.within("popup-menu").click(index, cx));
}

fn toasts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<(ToastKind, String)> {
    fx.ws.read_with(cx, |ws, _| ws.toasts())
}

fn zip_names(path: &Path) -> Vec<String> {
    let mut archive = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    (0..archive.len())
        .map(|i| archive.by_index(i).unwrap().name().to_string())
        .collect()
}

/// `ContextMenu.svelte` → `pane-mutations.ts`: Compress to ZIP writes
/// "<name>.zip" beside the selection; Extract to Folder unpacks into a new
/// folder named after the archive; Extract Here refuses to overwrite and
/// says so. The listing shows each result without a watcher event.
#[gpui_kit::test]
fn compress_and_extract_run_over_the_platform_archive_engine(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // Open, Open with…, ─, Cut, Copy, Copy Path, ─, Rename, Delete, Hide,
    // ─, Compress to ZIP.
    menu_item(cx, &fx, "notes.txt", 11);
    let zip = fx.root.join("notes.zip");
    wait_for(cx, &fx, "the archive", |cx, fx| {
        names(cx, fx).contains(&"notes.zip".to_string())
    });
    assert_eq!(zip_names(&zip), ["notes.txt"]);

    // A ZIP adds ─, Extract Here, Extract to Folder after Hide.
    menu_item(cx, &fx, "notes.zip", 12);
    wait_for(cx, &fx, "the extracted folder", |cx, fx| {
        names(cx, fx).contains(&"notes".to_string())
    });
    assert_eq!(
        fs::read_to_string(fx.root.join("notes/notes.txt")).unwrap(),
        "notes"
    );

    fs::write(fx.root.join("notes.txt"), "kept").unwrap();
    menu_item(cx, &fx, "notes.zip", 11);
    wait_for(cx, &fx, "the refusal", |cx, fx| {
        toasts(cx, fx)
            .iter()
            .any(|(k, m)| *k == ToastKind::Error && m.starts_with("Extract failed: "))
    });
    assert_eq!(
        fs::read_to_string(fx.root.join("notes.txt")).unwrap(),
        "kept",
        "Extract Here never overwrites"
    );
    let jobs = cx.read(|cx| AppState::get(cx).jobs.all().to_vec());
    assert!(
        jobs.iter()
            .any(|j| j.kind == explorer_gpui::model::jobs::JobKind::Compress
                && j.label == "notes.txt"),
        "the jobs panel lists the compression by its item: {jobs:?}"
    );
}

/// The jobs panel's Cancel stops an archive job: the platform removes the
/// partial output, the job leaves without "Complete" and an info toast says
/// so (`runArchiveJob`).
#[gpui_kit::test]
fn a_cancelled_compression_leaves_nothing_and_says_so(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    menu_item(cx, &fx, "notes.txt", 11);
    // Before the worker runs: the registry keeps an early cancel.
    cx.update(|cx| {
        let id = AppState::get(cx).jobs.all()[0].id;
        explorer_gpui::ui::jobs::cancel(id, cx);
    });
    wait_for(cx, &fx, "the cancel toast", |cx, fx| {
        toasts(cx, fx)
            .iter()
            .any(|(k, m)| *k == ToastKind::Info && m == "Compression cancelled")
    });
    assert!(!fx.root.join("notes.zip").exists());
    assert!(cx.read(|cx| AppState::get(cx).jobs.is_empty()));
}

/// Create Symlink links the entry as "<name> - Link.<ext>" (#2128, the extension kept) in the listed folder,
/// through the platform's entry plan, and the listing shows it.
#[cfg(unix)]
#[gpui_kit::test]
fn create_symlink_links_the_entry_beside_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // … ─, Compress to ZIP, Create Symlink.
    menu_item(cx, &fx, "notes.txt", 12);
    wait_for(cx, &fx, "the link", |cx, fx| {
        names(cx, fx).contains(&"notes - Link.txt".to_string())
    });
    let link = fx.root.join("notes - Link.txt");
    assert!(fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(fs::read_to_string(&link).unwrap(), "notes");
}

/// Set as Desktop Background is offered for images only and goes through
/// the wallpaper seam (never the real desktop here): a partial change
/// gives the backend's notice, a failure says why.
#[gpui_kit::test]
fn set_as_desktop_background_goes_through_the_wallpaper_backend(cx: &mut TestAppContext) {
    let asked: Rc<std::cell::RefCell<Vec<String>>> = Rc::default();
    let log = asked.clone();
    let fx = fixture_with(cx, move |state| {
        state.wallpaper = Rc::new(move |path: String| {
            log.borrow_mut().push(path.clone());
            Box::pin(async move {
                if path.ends_with("bad.png") {
                    Err("no wallpaper tool".to_string())
                } else {
                    Ok(Some(
                        "Could only change wallpaper on some displays".to_string(),
                    ))
                }
            })
        });
    });
    fs::write(fx.root.join("photo.png"), b"\x89PNG").unwrap();
    fs::write(fx.root.join("bad.png"), b"\x89PNG").unwrap();
    cx.update(|cx| AppState::dirs_changed(cx, vec![s(&fx.root)]));
    wait_for(cx, &fx, "the images", |cx, fx| {
        names(cx, fx).contains(&"photo.png".to_string())
    });
    // Open, Open with…, Set as Desktop Background.
    menu_item(cx, &fx, "photo.png", 2);
    wait_for(cx, &fx, "the notice", |cx, fx| {
        toasts(cx, fx)
            .iter()
            .any(|(_, m)| m == "Could only change wallpaper on some displays")
    });
    menu_item(cx, &fx, "bad.png", 2);
    wait_for(cx, &fx, "the failure", |cx, fx| {
        toasts(cx, fx)
            .iter()
            .any(|(k, m)| *k == ToastKind::Error && m == "Set wallpaper failed: no wallpaper tool")
    });
    assert_eq!(
        *asked.borrow(),
        [s(&fx.root.join("photo.png")), s(&fx.root.join("bad.png"))]
    );
}

/// Hide takes an entry out of the listing and records it in
/// `manual-hidden.json`, the WebView's file and format; "Show manually
/// hidden" brings it back ghosted, with Unhide in its menu.
#[gpui_kit::test]
fn hide_and_unhide_follow_the_manual_hidden_file(cx: &mut TestAppContext) {
    let config = tempfile::tempdir().unwrap();
    let file = config.path().join("manual-hidden.json");
    let fx = fixture_at(cx, Some(config.path().join("gpui-state.json")), |state| {
        state.config_watcher = Rc::new(ManualConfigWatcher::default());
    });
    // The WebView hid something elsewhere since this shell started.
    fs::write(&file, r#"{"/elsewhere": ["kept"]}"#).unwrap();
    // Open, Open with…, ─, Cut, Copy, Copy Path, ─, Rename, Delete, Hide.
    menu_item(cx, &fx, "notes.txt", 9);
    settle(cx, &fx);
    assert!(!names(cx, &fx).contains(&"notes.txt".to_string()));
    let cursor = pane(cx, &fx, |st| st.cursor().map(|i| st.path_at(i)));
    assert_eq!(
        cursor,
        Some(s(&fx.root.join("zeta.md"))),
        "the cursor moves to the row now in the hidden row's place"
    );
    let saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        saved,
        serde_json::json!({ common::slashed(&fx.root): ["notes.txt"], "/elsewhere": ["kept"] }),
        "the other shell's change survives"
    );

    cx.update(|cx| AppState::update_settings(cx, |s| s.show_manually_hidden = true));
    settle(cx, &fx);
    assert!(names(cx, &fx).contains(&"notes.txt".to_string()));
    let ghost = fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane()
            .read(cx)
            .ghost(&s(&fx.root.join("notes.txt")), cx)
    });
    assert!(
        ghost.is_some_and(|g| g.quiet_name && g.icon_opacity < 1.0),
        "shown ghosted: {ghost:?}"
    );
    // The same slot now reads Unhide.
    menu_item(cx, &fx, "notes.txt", 9);
    settle(cx, &fx);
    let saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(saved, serde_json::json!({ "/elsewhere": ["kept"] }));
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_manually_hidden = false));
    settle(cx, &fx);
    assert!(names(cx, &fx).contains(&"notes.txt".to_string()));
}

/// #2093: `manual-hidden.json` is written by per-key merges through the
/// platform's writer, so a broken file is refused, never replaced: the
/// entry hides for this session and the user's text stays as it was.
#[gpui_kit::test]
fn a_broken_manual_hidden_file_is_never_overwritten(cx: &mut TestAppContext) {
    let config = tempfile::tempdir().unwrap();
    let file = config.path().join("manual-hidden.json");
    let fx = fixture_at(cx, Some(config.path().join("gpui-state.json")), |state| {
        state.config_watcher = Rc::new(ManualConfigWatcher::default());
    });
    fs::write(&file, "{broken").unwrap();
    menu_item(cx, &fx, "notes.txt", 9);
    settle(cx, &fx);
    assert!(!names(cx, &fx).contains(&"notes.txt".to_string()));
    assert_eq!(fs::read_to_string(&file).unwrap(), "{broken");
}

/// `7fb49e5f0`, A:088, `4d9895cc3`, `48ea0feac`: inline rename draws its
/// box in the row and inline create its row in every view, and New Folder
/// works in an empty folder (the empty state used to replace the create
/// row).
#[gpui_kit::test]
fn rename_and_create_are_inline_in_every_view_even_in_an_empty_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let mut current = "notes".to_string();
    for (view, tag) in [
        (CommandId::ViewDetails, "d"),
        (CommandId::ViewList, "l"),
        (CommandId::ViewTiles, "t"),
    ] {
        run(cx, &fx, view);
        let root = s(&fx.root);
        fx.ws.update(cx, |ws, cx| ws.navigate_active(&root, cx));
        settle(cx, &fx);
        select(cx, &fx, &current);
        keys(cx, &fx, "f2");
        assert!(
            with_window(cx, &fx, |w, _| w.try_find("rename-editor").is_some()),
            "{view:?}: the rename box is drawn in the view"
        );
        let next = format!("{tag}-renamed");
        type_text(cx, &fx, &next);
        press(cx, &fx, "enter");
        assert!(fx.root.join(format!("{next}.txt")).is_file(), "{view:?}");
        current = next;

        let empty = fx.root.join(format!("empty-{tag}"));
        fs::create_dir(&empty).unwrap();
        let target = s(&empty);
        fx.ws.update(cx, |ws, cx| ws.navigate_active(&target, cx));
        settle(cx, &fx);
        keys(cx, &fx, "ctrl-shift-n");
        assert!(
            with_window(cx, &fx, |w, _| w.try_find("create-row").is_some()),
            "{view:?}: the create row shows in an empty folder"
        );
        type_text(cx, &fx, "made");
        press(cx, &fx, "enter");
        assert!(empty.join("made").is_dir(), "{view:?}: created");
    }
}

/// A:151: Enter commits an inline edit, and the blur that follows while
/// the commit is still running does not commit it a second time.
#[gpui_kit::test]
fn enter_then_blur_commits_an_inline_edit_once(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // Only a blur inside the active window commits (switching apps keeps it).
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    keys(cx, &fx, "ctrl-shift-n");
    type_text(cx, &fx, "made");
    // Enter, then focus moves away before the create has landed.
    cx.update_window(fx.handle, |_, w, cx| w.press("enter", cx))
        .unwrap();
    let active = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    cx.update_window(fx.handle, |_, w, cx| {
        let list = active.read(cx).focus_handle_ref().clone();
        w.focus(&list, cx);
    })
    .unwrap();
    settle(cx, &fx);
    assert!(fx.root.join("made").is_dir());
    let made: Vec<String> = names(cx, &fx)
        .into_iter()
        .filter(|n| n.starts_with("made"))
        .collect();
    assert_eq!(made, ["made"], "one folder");
    assert!(
        !toasts(cx, &fx).iter().any(|(k, _)| *k == ToastKind::Error),
        "{:?}",
        toasts(cx, &fx)
    );
    assert!(
        pane(cx, &fx, |st| st.edit.is_none()),
        "no second edit left with an error"
    );
}

/// A:136, `b9765cd60`, A:137: a folder copied and pasted in its own folder
/// becomes one "<name> - Copy" holding its contents (not nested inside a
/// copy of itself), and one Ctrl+V pastes once.
#[gpui_kit::test]
fn a_folder_pasted_beside_itself_is_one_full_copy(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("alpha/inner.txt"), "inner").unwrap();
    fs::create_dir(fx.root.join("alpha/sub")).unwrap();
    fs::write(fx.root.join("alpha/sub/deep.txt"), "deep").unwrap();
    select(cx, &fx, "a");
    keys(cx, &fx, "ctrl-c");
    keys(cx, &fx, "ctrl-v");
    let copy = fx.root.join("alpha - Copy");
    assert_eq!(fs::read_to_string(copy.join("inner.txt")).unwrap(), "inner");
    assert_eq!(
        fs::read_to_string(copy.join("sub/deep.txt")).unwrap(),
        "deep"
    );
    assert!(!copy.join("alpha").exists(), "not nested in itself");
    let copies: Vec<String> = fs::read_dir(&fx.root)
        .unwrap()
        .filter_map(|e| e.unwrap().file_name().into_string().ok())
        .filter(|n| n.starts_with("alpha"))
        .collect();
    assert_eq!(copies.len(), 2, "one paste, one copy: {copies:?}");
}

/// A:175, `909e1528c`: choosing Cut or Copy in the context menu closes it.
#[gpui_kit::test]
fn the_context_menu_closes_after_cut_and_copy(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let open =
        |cx: &mut TestAppContext| with_window(cx, &fx, |w, _| w.try_find("popup-menu").is_some());
    // Open, Open with…, ─, Cut, Copy
    menu_item(cx, &fx, "notes.txt", 3);
    settle(cx, &fx);
    assert!(!open(cx), "Cut closed the menu");
    assert!(is_cut(cx, &fx.root.join("notes.txt")));
    menu_item(cx, &fx, "zeta.md", 4);
    settle(cx, &fx);
    assert!(!open(cx), "Copy closed the menu");
    assert!(!is_cut(cx, &fx.root.join("zeta.md")));
}

/// L:1594: a symlink to a folder is an entry of its own, so dropping it
/// into the folder it points at moves the link there (it is not "a folder
/// into itself"), and the target keeps its contents.
#[cfg(unix)]
#[gpui_kit::test]
fn a_link_to_a_folder_drops_into_that_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    fs::write(alpha.join("kept.txt"), "kept").unwrap();
    let link = fx.root.join("link");
    std::os::unix::fs::symlink(&alpha, &link).unwrap();
    keys(cx, &fx, "f5");
    assert!(names(cx, &fx).contains(&"link".to_string()));
    let (from, to) = (entry_id(&link), entry_id(&alpha));
    with_window(cx, &fx, |w, cx| w.drag_to(from.clone(), to.clone(), cx));
    settle(cx, &fx);
    assert!(
        fs::symlink_metadata(alpha.join("link")).is_ok_and(|m| m.file_type().is_symlink()),
        "the link moved into its target"
    );
    assert!(fs::symlink_metadata(&link).is_err(), "and left its folder");
    assert_eq!(fs::read_to_string(alpha.join("kept.txt")).unwrap(), "kept");
}

// ── Drag and drop ─────────────────────────────────────────────────────────

/// A:123, A:200, `a2d7f5d3a`, A:148: dragging a selected row drags the
/// whole selection, and rows drag and take drops in every view, folders
/// included (Tiles once could not drag folders).
#[gpui_kit::test]
fn a_selected_row_drags_the_whole_selection_in_every_view(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let tags = ["d", "l", "t"];
    for tag in tags {
        fs::write(fx.root.join(format!("x{tag}.txt")), "x").unwrap();
        fs::write(fx.root.join(format!("y{tag}.txt")), "y").unwrap();
        fs::create_dir(fx.root.join(format!("k{tag}"))).unwrap();
    }
    keys(cx, &fx, "f5");
    for (view, tag) in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ]
    .into_iter()
    .zip(tags)
    {
        run(cx, &fx, view);
        let (x, y) = (
            fx.root.join(format!("x{tag}.txt")),
            fx.root.join(format!("y{tag}.txt")),
        );
        with_window(cx, &fx, |w, cx| w.click(entry_id(&x), cx));
        settle(cx, &fx);
        with_window(cx, &fx, |w, cx| {
            w.click_with_modifiers(entry_id(&y), gpui_kit::Modifiers::control(), cx)
        });
        settle(cx, &fx);
        let alpha = entry_id(&fx.root.join("alpha"));
        with_window(cx, &fx, |w, cx| w.drag_to(entry_id(&x), alpha.clone(), cx));
        settle(cx, &fx);
        for f in [&x, &y] {
            let name = f.file_name().unwrap();
            assert!(
                fx.root.join("alpha").join(name).is_file(),
                "{view:?}: {name:?} moved with the selection"
            );
        }
        let folder = fx.root.join(format!("k{tag}"));
        let beta = entry_id(&fx.root.join("beta"));
        with_window(cx, &fx, |w, cx| {
            w.drag_to(entry_id(&folder), beta.clone(), cx)
        });
        settle(cx, &fx);
        assert!(
            fx.root.join(format!("beta/k{tag}")).is_dir(),
            "{view:?}: a folder drags too"
        );
    }
}

/// `bd4ada48b`: a drop on a folder row is that row's alone; the list
/// background under it does not take the same drop. A copy-drag from the
/// other pane onto a folder copies into that folder only.
#[gpui_kit::test]
fn a_drop_on_a_folder_row_is_handled_once(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("beta/b.txt"), "b").unwrap();
    keys(cx, &fx, "ctrl-shift-d");
    keys(cx, &fx, "alt-right");
    let beta = s(&fx.root.join("beta"));
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&beta, cx));
    settle(cx, &fx);
    let copy_modifier = if cfg!(target_os = "macos") {
        gpui_kit::Modifiers::alt()
    } else {
        gpui_kit::Modifiers::control()
    };
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_modifiers_change(copy_modifier);
    let (from, to) = (
        entry_id(&fx.root.join("beta/b.txt")),
        entry_id(&fx.root.join("alpha")),
    );
    // Details rows are as wide as their columns, wider than a half pane:
    // press and drop near each row's start, on its name.
    with_window(cx, &fx, |w, cx| {
        let (a, b) = (w.find(from.clone()).bounds(), w.find(to.clone()).bounds());
        let start = point(a.origin.x + px(40.), a.center().y);
        let end = point(b.origin.x + px(40.), b.center().y);
        w.drag(start, end, cx);
    });
    settle(cx, &fx);
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_modifiers_change(gpui_kit::Modifiers::none());
    assert!(fx.root.join("alpha/b.txt").is_file(), "copied into alpha");
    assert!(
        !fx.root.join("b.txt").exists(),
        "the list it was dropped over took no second copy"
    );
    assert!(fx.root.join("beta/b.txt").is_file());
}

/// Presses on `from`, starts a drag and holds it over each of `over`.
fn hold_drag_over(
    cx: &mut TestAppContext,
    fx: &Fixture,
    from: Point<Pixels>,
    over: &[Point<Pixels>],
) {
    use gpui_kit::test::TestEventExt as _;
    cx.update_window(fx.handle, |_, w, cx| {
        w.pointer_move(from, None, cx);
        w.pointer_down(from, gpui_kit::MouseButton::Left, cx);
        w.pointer_move(
            point(from.x + px(12.), from.y + px(12.)),
            Some(gpui_kit::MouseButton::Left),
            cx,
        );
        for at in over {
            w.pointer_move(*at, Some(gpui_kit::MouseButton::Left), cx);
        }
    })
    .unwrap();
    settle(cx, fx);
}

fn paint_at(
    cx: &mut TestAppContext,
    fx: &Fixture,
    at: Point<Pixels>,
) -> Option<common::paint::Paint> {
    with_window(cx, fx, |w, cx| w.render_frame(cx));
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    common::paint::top_paint(&quads, scale, point(f32::from(at.x), f32::from(at.y)))
}

/// A:196, `781670d86`: a folder row under a drag keeps its drop tint
/// wherever over it the pointer moves (its icon, its name, its empty end:
/// the WebView's per-element dragleave made it blink), and the list's own
/// folder takes no tint for items already in it (a no-op drop).
#[gpui_kit::test]
fn the_drop_tint_holds_over_a_folder_and_skips_a_no_op_drop(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let notes = find_bounds(cx, &fx, entry_id(&fx.root.join("notes.txt")));
    let alpha = find_bounds(cx, &fx, entry_id(&fx.root.join("alpha")));
    let pane_id = fx.ws.read_with(cx, |ws, cx| ws.active_pane().read(cx).id);
    let list = find_bounds(cx, &fx, format!("pane-{pane_id}"));
    // A spot on alpha's row away from its text, and one on the empty list.
    let row_spot = point(alpha.left() + px(4.), alpha.center().y);
    let empty_spot = point(list.center().x, list.bottom() - px(20.));
    let rest_empty = paint_at(cx, &fx, empty_spot);
    let grab = point(notes.left() + px(40.), notes.center().y);
    let positions = [
        point(alpha.left() + px(20.), alpha.center().y),
        point(alpha.left() + px(60.), alpha.center().y),
        point(alpha.left() + alpha.size.width * 0.8, alpha.center().y),
    ];
    // A file row is no drop target: the same drag over it draws what a
    // row under a drag draws without the tint.
    let zeta = find_bounds(cx, &fx, entry_id(&fx.root.join("zeta.md")));
    let zeta_spot = point(zeta.left() + px(4.), zeta.center().y);
    hold_drag_over(
        cx,
        &fx,
        grab,
        &[point(zeta.left() + px(60.), zeta.center().y)],
    );
    let untinted = paint_at(cx, &fx, zeta_spot);
    cx.update_window(fx.handle, |_, w, cx| cx.stop_active_drag(w))
        .unwrap();
    settle(cx, &fx);
    let mut tints = Vec::new();
    for at in positions {
        hold_drag_over(cx, &fx, grab, &[at]);
        let tinted = paint_at(cx, &fx, row_spot);
        assert_ne!(tinted, untinted, "{at:?}: the folder takes the drop tint");
        tints.push(tinted);
        cx.update_window(fx.handle, |_, w, cx| cx.stop_active_drag(w))
            .unwrap();
        settle(cx, &fx);
    }
    assert!(
        tints.windows(2).all(|p| p[0] == p[1]),
        "one tint: {tints:?}"
    );

    hold_drag_over(cx, &fx, grab, &[empty_spot]);
    assert_eq!(
        paint_at(cx, &fx, empty_spot),
        rest_empty,
        "no tint for a drop into the folder it came from"
    );
    cx.update_window(fx.handle, |_, w, cx| cx.stop_active_drag(w))
        .unwrap();
}

/// `781670d86`'s no-op rule on a row: a folder dragged over its own row
/// takes no drop tint (it cannot drop into itself), while another folder
/// under the same drag does.
#[gpui_kit::test]
fn a_folder_dragged_over_its_own_row_takes_no_drop_tint(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let alpha = find_bounds(cx, &fx, entry_id(&fx.root.join("alpha")));
    let beta = find_bounds(cx, &fx, entry_id(&fx.root.join("beta")));
    let grab = point(alpha.left() + alpha.size.width * 0.3, alpha.center().y);
    let spot = |row: Bounds<Pixels>| point(row.left() + px(4.), row.center().y);
    let over = |row: Bounds<Pixels>| point(row.left() + row.size.width * 0.8, row.center().y);
    // Every paint under `at`, not just the top one.
    let paints_at = |cx: &mut TestAppContext, at: Point<Pixels>| {
        with_window(cx, &fx, |w, cx| w.render_frame(cx));
        let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
        let at = point(f32::from(at.x), f32::from(at.y));
        quads
            .iter()
            .filter_map(|q| common::paint::paint_at(q, scale, at))
            .collect::<Vec<_>>()
    };
    hold_drag_over(cx, &fx, grab, &[over(beta)]);
    let tint = paint_at(cx, &fx, spot(beta)).expect("beta takes the drop tint");
    cx.update_window(fx.handle, |_, w, cx| cx.stop_active_drag(w))
        .unwrap();
    settle(cx, &fx);
    hold_drag_over(cx, &fx, grab, &[over(beta), over(alpha)]);
    let own = paints_at(cx, spot(alpha));
    assert!(
        !own.contains(&tint),
        "no tint over the dragged folder's own row: {own:?}"
    );
    cx.update_window(fx.handle, |_, w, cx| cx.stop_active_drag(w))
        .unwrap();
}

/// A:061, A:200: files dropped from another app are handled in the app:
/// every dropped path is copied into the listed folder (not one joined
/// path), the originals stay, and the pane stays where it was.
#[gpui_kit::test]
fn files_dropped_from_another_app_are_copied_in(cx: &mut TestAppContext) {
    use gpui_kit::{ExternalPaths, FileDropEvent};
    let fx = fixture(cx);
    let outside = tempfile::tempdir().unwrap();
    let (a, b) = (
        outside.path().join("one.txt"),
        outside.path().join("two.txt"),
    );
    fs::write(&a, "1").unwrap();
    fs::write(&b, "2").unwrap();
    let pane_id = fx.ws.read_with(cx, |ws, cx| ws.active_pane().read(cx).id);
    let list = find_bounds(cx, &fx, format!("pane-{pane_id}"));
    let at = point(list.center().x, list.bottom() - px(20.));
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_event(FileDropEvent::Entered {
        position: at,
        paths: ExternalPaths(vec![a.clone(), b.clone()].into()),
    });
    vcx.simulate_event(FileDropEvent::Submit { position: at });
    settle(cx, &fx);
    assert_eq!(fs::read_to_string(fx.root.join("one.txt")).unwrap(), "1");
    assert_eq!(fs::read_to_string(fx.root.join("two.txt")).unwrap(), "2");
    assert!(a.is_file() && b.is_file(), "copied, the originals stay");
    assert_eq!(path(cx, &fx), s(&fx.root), "the pane did not navigate");
}

// ── Workspace: tabs, panes, overlays ──────────────────────────────────────

fn tab_count(cx: &mut TestAppContext, fx: &Fixture) -> usize {
    fx.ws.read_with(cx, |ws, _| ws.workspace().tabs().len())
}

#[gpui_kit::test]
fn tabs_open_close_and_reopen(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // The custom title bar keeps the strip (and its one tab) on Linux and
    // Windows; macOS draws its native title bar and shows tabs from two.
    assert_eq!(
        with_window(cx, &fx, |w, _| w.try_find(("tab", 0usize)).is_some()),
        !cfg!(target_os = "macos"),
        "a single tab shows in the custom title bar"
    );
    keys(cx, &fx, "ctrl-t");
    assert_eq!(tab_count(cx, &fx), 2);
    assert!(with_window(cx, &fx, |w, _| w
        .try_find(("tab", 1usize))
        .is_some()));
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    keys(cx, &fx, "ctrl-shift-w");
    assert_eq!(tab_count(cx, &fx), 1);
    assert_eq!(path(cx, &fx), s(&fx.root));
    keys(cx, &fx, "ctrl-shift-t");
    assert_eq!(tab_count(cx, &fx), 2);
    assert_eq!(
        path(cx, &fx),
        s(&fx.root.join("alpha")),
        "restored tab keeps its folder"
    );
    with_window(cx, &fx, |w, cx| w.click(("tab", 0usize), cx));
    settle(cx, &fx);
    assert_eq!(path(cx, &fx), s(&fx.root));
}

#[gpui_kit::test]
fn dual_pane_split_focus_and_transfer(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-d");
    let panes = fx
        .ws
        .read_with(cx, |ws, _| ws.workspace().active_tab().panes().len());
    assert_eq!(panes, 2);
    // Navigate the new (focused) pane into alpha, then copy notes from the other.
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    keys(cx, &fx, "alt-right");
    assert_eq!(path(cx, &fx), s(&fx.root), "focus moved to the first pane");
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-shift-f5");
    assert!(
        fx.root.join("alpha/notes.txt").is_file(),
        "copied to the other pane's folder"
    );
    select(cx, &fx, "z");
    keys(cx, &fx, "f6");
    assert!(
        fx.root.join("alpha/zeta.md").is_file(),
        "F6 moves to the other pane"
    );
    assert!(!fx.root.join("zeta.md").exists());
    // Directional focus: the second pane sits to the right of the first.
    keys(cx, &fx, "alt-'");
    assert_eq!(path(cx, &fx), s(&fx.root.join("alpha")));
    keys(cx, &fx, "alt-l");
    assert_eq!(path(cx, &fx), s(&fx.root));
    keys(cx, &fx, "ctrl-shift-d");
    let panes = fx
        .ws
        .read_with(cx, |ws, _| ws.workspace().active_tab().panes().len());
    assert_eq!(panes, 1);
}

#[gpui_kit::test]
fn function_keys_do_not_act_on_files_while_typing_in_the_address_bar(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-d");
    keys(cx, &fx, "alt-right");
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-l");
    keys(cx, &fx, "f6");
    keys(cx, &fx, "delete");
    assert!(
        fx.root.join("notes.txt").exists(),
        "list commands stay with the list"
    );
    let dialog = with_window(cx, &fx, |w, cx| explorer_gpui::ui::modal::is_open(w, cx));
    assert!(!dialog);
}

#[gpui_kit::test]
fn command_palette_runs_the_chosen_command(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-p");
    assert!(with_window(cx, &fx, |w, _| w.try_find("picker").is_some()));
    type_text(cx, &fx, "hidden files");
    press(cx, &fx, "enter");
    assert!(
        with_window(cx, &fx, |w, _| w.try_find("picker").is_none()),
        "palette closes"
    );
    assert!(names(cx, &fx).contains(&".hidden".to_string()));
}

#[gpui_kit::test]
fn quick_open_navigates_to_a_nested_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // The shared search walks on its own threads and wakes this test.
    cx.executor().allow_parking();
    fs::create_dir_all(fx.root.join("alpha/deep/needle")).unwrap();
    keys(cx, &fx, "ctrl-p");
    type_text(cx, &fx, "needle");
    cx.executor().advance_clock(Duration::from_millis(200));
    wait_for(cx, &fx, "the walk", |cx, fx| {
        quick_open_labels(cx, fx).contains(&"needle".to_string())
    });
    press(cx, &fx, "enter");
    assert_eq!(path(cx, &fx), s(&fx.root.join("alpha/deep/needle")));
}

fn quick_open_labels(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    fx.ws.read_with(cx, |ws, cx| {
        ws.picker()
            .map(|p| p.read(cx).item_labels())
            .unwrap_or_default()
    })
}

fn sidebar_recent(cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| {
        ui::sidebar::sections(AppState::get(cx), AppState::now_ms())
            .into_iter()
            .filter(|s| s.title == "Recent")
            .flat_map(|s| s.rows.into_iter().map(|r| r.label))
            .collect()
    })
}

/// The sidebar's Recent ranks folders where files were opened, not every
/// folder browsed through (`4bf441b63`), and a folder that vanished leaves
/// Recent and Quick Open's recent list (A:034, A:051, A:168).
#[gpui_kit::test]
fn recent_follows_file_opens_and_drops_vanished_folders(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("beta/doc.txt"), "x").unwrap();
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    run(cx, &fx, CommandId::GoUp);
    assert_eq!(
        sidebar_recent(cx),
        Vec::<String>::new(),
        "browsing ranks nothing"
    );
    select(cx, &fx, "b");
    keys(cx, &fx, "enter");
    select(cx, &fx, "d");
    keys(cx, &fx, "enter");
    assert_eq!(*fx.launched.lock().unwrap(), [fx.root.join("beta/doc.txt")]);
    assert_eq!(
        sidebar_recent(cx),
        ["beta"],
        "opening a file ranks its folder"
    );
    run(cx, &fx, CommandId::GoUp);
    keys(cx, &fx, "ctrl-p");
    assert!(quick_open_labels(cx, &fx).contains(&"beta".to_string()));
    press(cx, &fx, "escape");

    fs::remove_dir_all(fx.root.join("beta")).unwrap();
    keys(cx, &fx, "ctrl-p");
    let labels = quick_open_labels(cx, &fx);
    assert!(
        !labels.iter().any(|l| l == "beta" || l == "doc.txt"),
        "vanished paths leave Quick Open: {labels:?}"
    );
    assert!(labels.contains(&"alpha".to_string()), "{labels:?}");
    assert_eq!(sidebar_recent(cx), Vec::<String>::new(), "and Recent");
}

/// Quick Open downvote (`quickopen-downvote.spec.ts`, #438): the row's
/// button and Ctrl+Delete drop a result from the Recent list at once, other
/// recents stay, and the folder's frecency falls without being forgotten.
#[gpui_kit::test]
fn quick_open_downvotes_drop_a_result_from_the_recent_list(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let (readme, notes) = (s(&fx.root.join("notes.txt")), s(&fx.root.join("zeta.md")));
    let alpha = s(&fx.root.join("alpha"));
    cx.update(|cx| {
        AppState::update_store(cx, |st| {
            for t in 1..=4 {
                st.record_access(&alpha, t * 1000);
            }
            st.add_recent(&notes, false);
            st.add_recent(&readme, false);
            st.add_recent(&alpha, true);
        })
    });
    keys(cx, &fx, "ctrl-p");
    let labels = quick_open_labels(cx, &fx);
    assert!(labels.contains(&"notes.txt".into()) && labels.contains(&"zeta.md".into()));
    let row = labels.iter().position(|l| l == "notes.txt").unwrap();
    // The button shows on the hovered row.
    with_window(cx, &fx, |w, cx| w.hover(("picker-item", row), cx));
    settle(cx, &fx);
    with_window(cx, &fx, |w, cx| w.click(("quick-open-downvote", row), cx));
    settle(cx, &fx);
    let labels = quick_open_labels(cx, &fx);
    assert!(!labels.contains(&"notes.txt".into()), "{labels:?}");
    assert!(labels.contains(&"zeta.md".into()), "other recents stay");
    assert!(
        fx.ws.read_with(cx, |ws, _| ws.picker().is_some()),
        "still open"
    );
    // Ctrl+Delete downvotes the highlighted row: exactly one fewer.
    let before = labels.len();
    keys(cx, &fx, "ctrl-delete");
    assert_eq!(quick_open_labels(cx, &fx).len(), before - 1);
    // Soft: alpha (the first row) keeps half its history.
    let frecency = cx.read(|cx| AppState::get(cx).store.frecency_of(&alpha, 4000));
    assert!(frecency > 0.0, "not a blacklist");
    let recent = cx.read(|cx| {
        AppState::get(cx)
            .store
            .recent
            .iter()
            .map(|e| e.path.clone())
            .collect::<Vec<_>>()
    });
    assert!(
        !recent.contains(&readme) && !recent.contains(&alpha),
        "{recent:?}"
    );
    // With a typed query the row is re-ranked, not hidden
    // (`session.rerank()`).
    type_text(cx, &fx, "zeta");
    assert!(quick_open_labels(cx, &fx).contains(&"zeta.md".into()));
    keys(cx, &fx, "ctrl-delete");
    assert!(
        quick_open_labels(cx, &fx).contains(&"zeta.md".into()),
        "still listed: {:?}",
        quick_open_labels(cx, &fx)
    );
}

/// Quick Open's footer offers Alt+D (`quickopen-debug.spec.ts`), which
/// shows each row's score breakdown and is remembered.
#[gpui_kit::test]
fn quick_open_alt_d_shows_the_score_breakdown(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-p");
    let footer = texts_in(cx, &fx, "picker-footer");
    assert!(footer.iter().any(|t| t == "Debug"), "{footer:?}");
    assert!(footer.iter().any(|t| t == "Downvote"), "{footer:?}");
    type_text(cx, &fx, "alpha");
    assert!(texts_in(cx, &fx, "quick-open-debug-0").is_empty());
    keys(cx, &fx, "alt-d");
    assert!(cx.read(|cx| AppState::get(cx).settings.quick_open_debug));
    assert!(texts_in(cx, &fx, "picker-footer")
        .iter()
        .any(|t| t == "Debug ON"));
    let lines = texts_in(cx, &fx, "quick-open-debug-0");
    assert!(lines.iter().any(|l| l.starts_with("name:")), "{lines:?}");
    assert!(lines.iter().any(|l| l == "dir:\u{d7}1.25"), "{lines:?}");
}

/// A typed query matches recent and frecent paths outside the pane's
/// folder at once (A:162, `45a050a3e`); the recursive walk waits for the
/// 150 ms trailing debounce (#600).
#[gpui_kit::test]
fn quick_open_matches_history_now_and_walks_after_the_debounce(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let elsewhere = tempfile::tempdir().unwrap();
    let wallpaper = explorer_gpui::domain::wire::canonicalize(elsewhere.path())
        .unwrap()
        .join("Wallpaper");
    fs::create_dir(&wallpaper).unwrap();
    keys(cx, &fx, "ctrl-l");
    type_text(cx, &fx, &s(&wallpaper));
    press(cx, &fx, "enter");
    keys(cx, &fx, "ctrl-l");
    type_text(cx, &fx, &s(&fx.root));
    press(cx, &fx, "enter");
    assert_eq!(path(cx, &fx), s(&fx.root));

    keys(cx, &fx, "ctrl-p");
    type_text(cx, &fx, "wallp");
    assert_eq!(
        quick_open_labels(cx, &fx),
        ["Wallpaper"],
        "found outside the walked folder, before any walk"
    );
    press(cx, &fx, "escape");

    // The folder's own entries match at once too (#385).
    keys(cx, &fx, "ctrl-p");
    type_text(cx, &fx, "zeta");
    assert_eq!(
        quick_open_labels(cx, &fx),
        ["zeta.md"],
        "the pane's own entry"
    );
    press(cx, &fx, "escape");

    cx.executor().allow_parking();
    fs::create_dir_all(fx.root.join("alpha/deep")).unwrap();
    fs::write(fx.root.join("alpha/deep/omega-nested.md"), "x").unwrap();
    keys(cx, &fx, "ctrl-p");
    type_text(cx, &fx, "omega-nes");
    std::thread::sleep(Duration::from_millis(300));
    settle(cx, &fx);
    assert!(
        quick_open_labels(cx, &fx).is_empty(),
        "no walk while typing (fake clock still inside the debounce)"
    );
    cx.executor().advance_clock(Duration::from_millis(200));
    wait_for(cx, &fx, "the walk", |cx, fx| {
        quick_open_labels(cx, fx) == ["omega-nested.md"]
    });
}

/// The folder a window or tab opens on is a visit like any other: Quick
/// Open's recent list offers it (`navigateTo` adds every resolved folder to
/// `recentFilesStore`, the startup load included).
#[gpui_kit::test]
fn quick_open_offers_the_folder_the_window_opened_on(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let name = fx.root.file_name().unwrap().to_str().unwrap().to_string();
    keys(cx, &fx, "ctrl-p");
    assert!(
        quick_open_labels(cx, &fx).contains(&name),
        "empty query: {:?}",
        quick_open_labels(cx, &fx)
    );
    type_text(cx, &fx, &name);
    assert!(
        quick_open_labels(cx, &fx).contains(&name),
        "typed: {:?}",
        quick_open_labels(cx, &fx)
    );
}

/// A folder becomes a recent visit only once it loads, under the path it
/// was listed at (`navigateTo` records the resolved path on success): a
/// typed path that fails to open is not offered again.
#[gpui_kit::test]
fn only_folders_that_load_are_recorded_as_visits(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let recents = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            AppState::get(cx)
                .store
                .recent
                .iter()
                .map(|e| e.path.clone())
                .collect::<Vec<_>>()
        })
    };
    let missing = s(&fx.root.join("no-such-folder"));
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane()
            .update(cx, |p, cx| p.navigate(&missing, cx))
    });
    settle(cx, &fx);
    assert!(pane(cx, &fx, |st| st.error().is_some()), "the load failed");
    assert!(!recents(cx).contains(&missing), "{:?}", recents(cx));

    let alpha = s(&fx.root.join("alpha"));
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |p, cx| p.navigate(&alpha, cx))
    });
    settle(cx, &fx);
    assert_eq!(recents(cx).first(), Some(&alpha));
}

fn quick_open_searching(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    fx.ws.read_with(cx, |ws, cx| {
        ws.picker().is_some_and(|p| p.read(cx).searching)
    })
}

/// While the walk runs, the local rows stay listed (the WebView keeps its
/// rows and shows "N scanned" with a spinner), and new input leaves the
/// running search: its results never land, the new query's do (#600, #615).
#[gpui_kit::test]
fn quick_open_keeps_local_rows_while_walking_and_new_input_leaves_the_old_walk(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    cx.executor().allow_parking();
    fs::create_dir_all(fx.root.join("alpha/deep")).unwrap();
    fs::write(fx.root.join("alpha/deep/zeta-old.txt"), "x").unwrap();
    fs::write(fx.root.join("alpha/deep/notes-new.txt"), "x").unwrap();
    let gate = explorer_platform::search::install_stream_gate_for_test(&fx.root);
    keys(cx, &fx, "ctrl-p");
    type_text(cx, &fx, "zeta");
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    gate.started.wait();
    settle(cx, &fx);
    assert!(quick_open_searching(cx, &fx), "the walk is held");
    assert_eq!(
        quick_open_labels(cx, &fx),
        ["zeta.md"],
        "the pane's own match stays listed while the walk runs"
    );
    assert!(
        with_window(cx, &fx, |w, _| w.try_find("quick-open-status").is_some()),
        "the search status shows"
    );
    let rendered = with_window(cx, &fx, |w, _| {
        (0..4usize)
            .filter(|i| w.try_find(("picker-item", *i)).is_some())
            .count()
    });
    assert_eq!(rendered, 1, "the row is drawn, not hidden behind a status");

    // New input while the old walk is held.
    for _ in 0.."zeta".len() {
        press(cx, &fx, "backspace");
    }
    type_text(cx, &fx, "notes-new");
    gate.release.wait();
    cx.executor().advance_clock(Duration::from_millis(200));
    wait_for(cx, &fx, "the new walk", |cx, fx| {
        !quick_open_searching(cx, fx)
    });
    assert_eq!(quick_open_labels(cx, &fx), ["notes-new.txt"]);
    assert!(
        with_window(cx, &fx, |w, _| w.try_find("quick-open-status").is_none()),
        "the status leaves once the walk is done"
    );
}

#[gpui_kit::test]
fn filter_bar_narrows_and_escape_restores(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-f");
    type_text(cx, &fx, "ta");
    assert_eq!(names(cx, &fx), ["beta", "zeta.md"]);
    press(cx, &fx, "escape");
    assert_eq!(names(cx, &fx).len(), 4);
}

/// Whether the filter bar is open (the workspace's field, the pane's flag).
fn filter_open(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    let (field, flag) = fx.ws.read_with(cx, |ws, cx| {
        (
            ws.filter_field(cx).is_some(),
            ws.active_pane().read(cx).state.filter_open,
        )
    });
    assert_eq!(field, flag, "the bar and the pane agree");
    field
}

/// FP review round 2, finding 1 (`resolveWindowKey`: "close-filter"
/// precedes every command): Escape outside a text field closes an open
/// filter, whatever Clear Selection's `when` says. From the list with
/// nothing selected, Clear Selection is unavailable, so only the surface
/// key can close it.
#[gpui_kit::test]
fn escape_from_the_list_closes_the_filter_with_nothing_selected(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    keys(cx, &fx, "ctrl-f");
    type_text(cx, &fx, "ta");
    assert_eq!(names(cx, &fx), ["beta", "zeta.md"]);
    // A press on the list's empty space below the rows: the list takes the
    // keyboard and the selection empties.
    let height = find_bounds(cx, &fx, "details-scroll").size.height;
    with_window(cx, &fx, |w, cx| {
        w.click_at("details-scroll", point(px(40.), height - px(12.)), cx)
    });
    settle(cx, &fx);
    assert!(selected(cx, &fx).is_empty(), "nothing selected");
    assert!(
        fx.ws.read_with(cx, |ws, cx| ws.filter_field(cx).is_some()),
        "the bar is still open"
    );
    keys(cx, &fx, "escape");
    assert!(!filter_open(cx, &fx), "Escape closed the filter");
    assert_eq!(names(cx, &fx).len(), 4, "the full listing is back");
}

/// The surface key runs instead of Clear Selection: with a selection,
/// Escape from the list closes the filter and keeps the selection.
#[gpui_kit::test]
fn escape_from_the_list_closes_the_filter_before_clearing_the_selection(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    keys(cx, &fx, "ctrl-f");
    type_text(cx, &fx, "ta");
    let zeta = entry_id(&fx.root.join("zeta.md"));
    with_window(cx, &fx, |w, cx| w.click(zeta.clone(), cx));
    settle(cx, &fx);
    assert_eq!(selected(cx, &fx), ["zeta.md"]);
    keys(cx, &fx, "escape");
    assert!(!filter_open(cx, &fx), "Escape closed the filter");
    assert_eq!(selected(cx, &fx), ["zeta.md"], "and kept the selection");
    keys(cx, &fx, "escape");
    assert!(selected(cx, &fx).is_empty(), "the next Escape clears it");
}

/// With the file menu open, Escape closes the menu (`ContextMenu.svelte`'s
/// own window listener) and the filter (`resolveWindowKey`) together.
#[gpui_kit::test]
fn escape_in_the_file_menu_closes_the_menu_and_the_filter(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    keys(cx, &fx, "ctrl-f");
    type_text(cx, &fx, "ta");
    let zeta = entry_id(&fx.root.join("zeta.md"));
    with_window(cx, &fx, |w, cx| w.right_click(zeta.clone(), cx));
    settle(cx, &fx);
    assert!(with_window(cx, &fx, |w, _| w
        .try_find("popup-menu")
        .is_some()));
    keys(cx, &fx, "escape");
    assert!(
        with_window(cx, &fx, |w, _| w.try_find("popup-menu").is_none()),
        "the menu closed"
    );
    assert!(!filter_open(cx, &fx), "and so did the filter");
}

/// Review round 5: the filter bar and the address bar sit inside the
/// pane's key context and keep their editing keys, as `window-keys.ts`
/// passes them to an `<input>`: Delete and Backspace edit (the pane's
/// commands bind with `!Input` for keys a field types) and Ctrl+A selects
/// the text (the field's own, deeper binding wins); the folder, the
/// list's selection and the rename state stay as they were.
#[gpui_kit::test]
fn the_filter_and_address_bars_keep_delete_backspace_and_select_all(cx: &mut TestAppContext) {
    for (field, open) in [("filter", "ctrl-f"), ("address", "ctrl-l")] {
        let fx = fixture(cx);
        select(cx, &fx, "notes");
        assert_eq!(selected(cx, &fx), ["notes.txt"]);
        keys(cx, &fx, open);
        let value = |cx: &mut TestAppContext| {
            fx.ws.read_with(cx, |ws, cx| {
                if field == "filter" {
                    ws.filter_field(cx)
                } else {
                    ws.address_field(cx).map(|(text, _)| text)
                }
                .unwrap_or_else(|| panic!("{field}: the field is open"))
            })
        };
        keys(cx, &fx, &common::field_chord("ctrl-a"));
        type_text(cx, &fx, "notesq");
        keys(cx, &fx, "backspace");
        assert_eq!(value(cx), "notes", "{field}: Backspace edits");
        keys(cx, &fx, "left delete");
        assert_eq!(value(cx), "note", "{field}: Delete edits");
        keys(cx, &fx, &common::field_chord("ctrl-a"));
        type_text(cx, &fx, "notes");
        assert_eq!(value(cx), "notes", "{field}: Ctrl+A selected the text");
        // Keys a field does not bind fall to nothing, not to the pane's
        // Rename and Delete Permanently.
        keys(cx, &fx, "f2 shift-delete");
        assert_eq!(selected(cx, &fx), ["notes.txt"], "{field}: the selection");
        assert!(pane(cx, &fx, |st| st.edit.is_none()), "{field}: no rename");
        assert!(
            fx.root.join("notes.txt").exists(),
            "{field}: nothing deleted"
        );
        assert!(
            !with_window(cx, &fx, |w, cx| {
                explorer_gpui::ui::modal::is_open(w, cx)
            }),
            "{field}: no delete prompt"
        );
    }
}

/// What GPUI painted on top at `p` (window px), if a solid colour.
fn top_colour(cx: &mut TestAppContext, fx: &Fixture, p: (f32, f32)) -> Option<gpui_kit::Hsla> {
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    match common::paint::top_paint(&quads, scale, gpui_kit::point(p.0, p.1)) {
        Some(common::paint::Paint::Solid(c)) => Some(c),
        _ => None,
    }
}

/// A:191 (#234): a palette summoned by its key paints its card and backdrop
/// at full strength on its first frame, with no entrance animation.
#[gpui_kit::test]
fn a_key_summoned_palette_paints_whole_on_its_first_frame(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // Motion on: the rule holds for every user, not only reduced motion.
    cx.update(|cx| cx.set_reduce_motion(false));
    cx.simulate_keystrokes(fx.handle, "ctrl-shift-p");
    cx.run_until_parked();
    with_window(cx, &fx, |w, cx| w.render_frame(cx));
    let picker = find_bounds(cx, &fx, "picker");
    let probes = [
        (20., 780.),
        (
            f32::from(picker.left()) + 3.,
            f32::from(picker.bottom()) - 3.,
        ),
    ];
    let first: Vec<_> = probes.iter().map(|p| top_colour(cx, &fx, *p)).collect();
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx, &fx);
    let settled: Vec<_> = probes.iter().map(|p| top_colour(cx, &fx, *p)).collect();
    assert_eq!(first, settled, "backdrop and card at full strength at once");
}

/// `KIT-2`: Ctrl+F opens `FilterBar.svelte`'s pill after the address bar,
/// which stays: 220px by 30px, its input transparent across it, the
/// accent edge and secondary fill of `:focus-within` while typing; the
/// bar's row holds its invariants at each width and zoom. Its clear
/// button shows once there is text and closes the bar, as `.filter-clear`
/// calls `close()`.
#[gpui_kit::test]
fn the_filter_is_a_pill_beside_the_address_bar_and_its_clear_closes_it(cx: &mut TestAppContext) {
    use common::layout::{self, Axis, Rect, Role};
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-f");
    assert!(filter_open(cx, &fx));
    assert!(
        !drawn(cx, &fx, "filter-clear".into()),
        "no clear button while empty"
    );
    // KIT-A-R2: `.filter-input::placeholder { color: var(--text-tertiary) }`
    // (`FilterBar.svelte:218-220`), not the kit's muted colour.
    let t = cx.update(|cx| explorer_gpui::ui::theme::Tokens::get(cx).t);
    let placeholder = fx
        .ws
        .read_with(cx, |ws, cx| ws.filter_placeholder_colour(cx))
        .expect("the bar is open");
    assert!(
        common::paint::same(placeholder, explorer_gpui::ui::theme::hsla(t.text_tertiary)),
        "the placeholder is --text-tertiary: {placeholder:?}"
    );
    type_text(cx, &fx, "ta");
    assert_eq!(names(cx, &fx), ["beta", "zeta.md"]);
    for zoom in [100u32, 150] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        settle(cx, &fx);
        let scale = zoom as f32 / 100.;
        for width in [700f32, 1200.] {
            gpui_kit::VisualTestContext::from_window(fx.handle, cx)
                .simulate_resize(size(px(width), px(800.)));
            settle(cx, &fx);
            let context = format!("{width}px at {zoom}%");
            let pill = find_bounds(cx, &fx, "filter-bar");
            let crumbs = find_bounds(cx, &fx, "breadcrumbs");
            // 220px wherever the bar has room; a pane narrower than that
            // shrinks it rather than painting past its edge.
            if width >= 1200. {
                assert!(
                    near(pill.size.width, px(220. * scale), 1.),
                    "{context}: {pill:?}"
                );
            } else {
                assert!(
                    pill.size.width <= px(220. * scale + 1.),
                    "{context}: {pill:?}"
                );
            }
            assert!(
                near(pill.size.height, px(30. * scale), 1.),
                "{context}: {pill:?}"
            );
            assert!(
                crumbs.right() <= pill.left(),
                "{context}: after the address bar"
            );
            assert!(
                near(crumbs.center().y, pill.center().y, 1.),
                "{context}: on the address bar's line"
            );
            let bar = Rect::of(find_bounds(cx, &fx, "nav-bar"));
            let surface = with_window(cx, &fx, |w, _| {
                layout::collect(w, "nav-bar", &["nav-bar"], bar, Axis::Y, |id| {
                    matches!(id, "breadcrumbs" | "filter-bar" | "nav-controls")
                        .then_some(Role::Item)
                })
            });
            layout::assert_clean(&surface, &context);
        }
    }
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 100.));
    settle(cx, &fx);
    let t = cx.update(|cx| explorer_gpui::ui::theme::Tokens::get(cx).t);
    let pill = find_bounds(cx, &fx, "filter-bar");
    let top = (f32::from(pill.center().x), f32::from(pill.top()) + 0.5);
    let inside = (f32::from(pill.center().x), f32::from(pill.center().y) + 8.);
    let is = |c: Option<gpui_kit::Hsla>, want| {
        c.is_some_and(|c| common::paint::same(c, explorer_gpui::ui::theme::hsla(want)))
    };
    assert!(
        is(top_colour(cx, &fx, top), t.accent),
        "focused: the accent edge"
    );
    assert!(
        is(top_colour(cx, &fx, inside), t.control_fill_secondary),
        "focused: the secondary control fill"
    );

    with_window(cx, &fx, |w, cx| w.click("filter-clear", cx));
    settle(cx, &fx);
    assert!(!filter_open(cx, &fx), "the clear button closes the bar");
    assert_eq!(names(cx, &fx).len(), 4, "and the listing is whole again");
}

/// `KIT-2`: the address field being edited is the address bar's own pill
/// (`.breadcrumbs-container.editing`): the same box as the breadcrumbs it
/// replaces, accent-edged while focused, not the kit's 24px box.
#[gpui_kit::test]
fn the_address_field_edits_inside_the_address_bars_pill(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let crumbs = find_bounds(cx, &fx, "breadcrumbs");
    keys(cx, &fx, "ctrl-l");
    let edit = find_bounds(cx, &fx, "address-bar-edit");
    assert!(
        near(edit.size.height, crumbs.size.height, 0.5),
        "{edit:?} / {crumbs:?}"
    );
    assert!(
        near(edit.left(), crumbs.left(), 0.5),
        "{edit:?} / {crumbs:?}"
    );
    assert!(
        near(edit.right(), crumbs.right(), 0.5),
        "{edit:?} / {crumbs:?}"
    );
    let t = cx.update(|cx| explorer_gpui::ui::theme::Tokens::get(cx).t);
    let top = (f32::from(edit.center().x), f32::from(edit.top()) + 0.5);
    assert!(
        top_colour(cx, &fx, top)
            .is_some_and(|c| common::paint::same(c, explorer_gpui::ui::theme::hsla(t.accent))),
        "focused: the accent edge"
    );
}

/// `KIT-A-R4`: the address pill draws `.breadcrumbs-container`'s `box-shadow:
/// inset 0 1px 0 var(--address-bar-highlight)` (`NavigationBar.svelte:565`):
/// a 1px line just inside its top edge in the theme's colour (`light.css:62`
/// white at .5, `dark.css:67` white at .04), the fill below it; Hairline
/// Ledger's `box-shadow: none` drops it, and while the address field is
/// focused `:focus-within`'s glow replaces it.
#[gpui_kit::test]
fn the_address_pill_draws_its_inset_top_highlight(cx: &mut TestAppContext) {
    use explorer_gpui::domain::theme::Rgba;
    let hsla = explorer_gpui::ui::theme::hsla;
    for (layout, drawn) in [
        (explorer_gpui::domain::layout::DEFAULT_ID, true),
        ("hairline-ledger", false),
    ] {
        let fx = fixture_with(cx, |s| s.settings.layout_theme = layout.to_string());
        let t = cx.update(|cx| explorer_gpui::ui::theme::Tokens::get(cx).t);
        let line = if t.dark {
            Rgba(255, 255, 255, 10)
        } else {
            Rgba(255, 255, 255, 128)
        };
        let is_line =
            |c: Option<gpui_kit::Hsla>| c.is_some_and(|c| common::paint::same(c, hsla(line)));
        let crumbs = find_bounds(cx, &fx, "breadcrumbs");
        let x = f32::from(crumbs.center().x);
        let top = f32::from(crumbs.top());
        assert_eq!(
            is_line(top_colour(cx, &fx, (x, top + 1.5))),
            drawn,
            "{layout}: the line inside the top edge"
        );
        assert!(
            !is_line(top_colour(cx, &fx, (x, top + 3.5))),
            "{layout}: one pixel tall"
        );
        assert!(
            !is_line(top_colour(cx, &fx, (x, top + 0.5))),
            "{layout}: under the border, not over it"
        );
        keys(cx, &fx, "ctrl-l");
        let edit = find_bounds(cx, &fx, "address-bar-edit");
        let at = (f32::from(edit.center().x), f32::from(edit.top()) + 1.5);
        assert!(
            !is_line(top_colour(cx, &fx, at)),
            "{layout}: the focused field's glow replaces it"
        );
    }
}

/// PIX-2(u) (new-folder-tiles): in Tiles the box sits in the create
/// tile's flex column, where `.new-folder-input`'s `flex: 1` (a 0% basis on
/// a `fit-content` column) overrides its `height: 24px`: it is one 13px
/// `normal` line and its 1px edges tall, 24px at 140% where the WebView
/// draws 24 (the shell drew 34).
#[gpui_kit::test]
fn the_tiles_new_folder_box_is_one_line_tall(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewTiles);
    keys(cx, &fx, "ctrl-shift-n");
    for zoom in [100f32, 140.] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        settle(cx, &fx);
        let b = find_bounds(cx, &fx, "new-folder-input");
        let want = (13. * 1.2109375 + 2.) * zoom / 100.;
        assert!(
            near(b.size.height, px(want), 1.0),
            "{zoom}%: {want}px: {b:?}"
        );
    }
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 100.));
}

/// `KIT-3`: the new-folder box is `.new-folder-input`: accent-edged while
/// it is shown (it only shows while naming), `--control-fill` inside, and
/// `#c42b1c` once the name is refused (`.error`), not the kit's grey box.
#[gpui_kit::test]
fn the_new_folder_box_is_accent_edged_and_red_when_refused(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-n");
    let t = cx.update(|cx| explorer_gpui::ui::theme::Tokens::get(cx).t);
    let hsla = explorer_gpui::ui::theme::hsla;
    let edge = |cx: &mut TestAppContext| {
        let b = find_bounds(cx, &fx, "new-folder-input");
        let top = (f32::from(b.center().x), f32::from(b.top()) + 0.5);
        top_colour(cx, &fx, top)
    };
    let b = find_bounds(cx, &fx, "new-folder-input");
    assert!(near(b.size.height, px(24.), 0.5), "24px: {b:?}");
    assert!(
        edge(cx).is_some_and(|c| common::paint::same(c, hsla(t.accent))),
        "the accent edge at rest"
    );
    type_text(cx, &fx, "a/b");
    press(cx, &fx, "enter");
    assert!(
        pane(cx, &fx, |st| st
            .edit
            .as_ref()
            .is_some_and(|e| e.error().is_some())),
        "the name is refused"
    );
    let red = explorer_gpui::domain::theme::Rgba::hex(0xc42b1c);
    assert!(
        edge(cx).is_some_and(|c| common::paint::same(c, hsla(red))),
        "the error edge"
    );
}

#[gpui_kit::test]
fn address_bar_navigates_to_a_typed_path(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-l");
    type_text(cx, &fx, &s(&fx.root.join("beta")));
    press(cx, &fx, "enter");
    assert_eq!(path(cx, &fx), s(&fx.root.join("beta")));
}

/// `address-bar.spec.ts`: a typed path that does not exist shows the
/// "Unable to access folder" state naming it, and no rows.
#[gpui_kit::test]
fn a_typed_path_that_does_not_exist_shows_the_error_state(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-l");
    type_text(cx, &fx, &s(&fx.root.join("does-not-exist-xyz")));
    press(cx, &fx, "enter");
    let shown: Vec<String> = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .map(|t| t.text().to_string())
            .collect()
    });
    assert!(
        shown.iter().any(|t| t == "Unable to access folder"),
        "{shown:?}"
    );
    // The whole path: the crumb shows only its name, the status bar its
    // path without the leading separator.
    let missing = s(&fx.root.join("does-not-exist-xyz"));
    assert!(
        shown.iter().any(|t| t.contains(&missing)),
        "the message names the path: {shown:?}"
    );
    assert_eq!(names(cx, &fx), Vec::<String>::new(), "no listing");
}

/// `address-bar-shortcuts.spec.ts`: Ctrl+T while the address field has
/// the keyboard opens a new tab, which becomes the active one.
#[gpui_kit::test]
fn ctrl_t_from_the_address_field_opens_a_new_tab(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-l");
    let ws = fx.ws.clone();
    assert!(
        with_window(cx, &fx, |w, cx| ws.read(cx).address_focused(w, cx)),
        "the field has the keyboard"
    );
    keys(cx, &fx, "ctrl-t");
    assert_eq!(tab_count(cx, &fx), 2);
    let active = fx.ws.read_with(cx, |ws, _| ws.workspace().active_index());
    assert_eq!(active, 1, "the new tab is active");
    assert_eq!(names(cx, &fx), ["alpha", "beta", "notes.txt", "zeta.md"]);
}

/// Address-bar suggestions list folders off the UI thread after a 150 ms
/// trailing debounce (A:161), so typing never waits on `read_dir`, and a
/// symlinked folder counts as a folder (A:127).
#[cfg(unix)]
#[gpui_kit::test]
fn address_suggestions_are_debounced_and_include_symlinked_folders(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    std::os::unix::fs::symlink(fx.root.join("alpha"), fx.root.join("alias")).unwrap();
    std::os::unix::fs::symlink(fx.root.join("notes.txt"), fx.root.join("anote")).unwrap();
    let suggestions = |cx: &mut TestAppContext| {
        fx.ws
            .read_with(cx, |ws, _| ws.address_suggestions().to_vec())
    };
    keys(cx, &fx, "ctrl-l");
    let typed = explorer_gpui::domain::paths::join(&s(&fx.root), "a");
    // Select-all then type replaces the path.
    type_text(cx, &fx, &typed);
    assert!(
        suggestions(cx).is_empty(),
        "no listing until the typing pauses"
    );
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert_eq!(
        suggestions(cx),
        [s(&fx.root.join("alias")), s(&fx.root.join("alpha"))],
        "folders and folder links, never files or file links"
    );
}

/// `BreadcrumbAutocomplete.svelte`: with suggestions open, the arrows move
/// the highlight and Tab applies it (the folder and a slash) and keeps the
/// keyboard in the field; with none, Tab leaves the field as usual.
#[gpui_kit::test]
fn address_tab_applies_a_suggestion_and_keeps_the_field(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::create_dir(fx.root.join("alps")).unwrap();
    let value = |cx: &mut TestAppContext| {
        fx.ws
            .read_with(cx, |ws, cx| ws.address_field(cx).map(|(v, _)| v))
    };
    let focused = |cx: &mut TestAppContext| {
        let ws = fx.ws.clone();
        with_window(cx, &fx, move |w, cx| ws.read(cx).address_focused(w, cx))
    };
    keys(cx, &fx, "ctrl-l");
    type_text(
        cx,
        &fx,
        &explorer_gpui::domain::paths::join(&s(&fx.root), "al"),
    );
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    let listed = fx
        .ws
        .read_with(cx, |ws, _| ws.address_suggestions().to_vec());
    assert_eq!(
        listed,
        [s(&fx.root.join("alpha")), s(&fx.root.join("alps"))]
    );
    keys(cx, &fx, "down");
    keys(cx, &fx, "down");
    keys(cx, &fx, "tab");
    assert!(focused(cx), "Tab kept the keyboard in the field");
    assert_eq!(
        value(cx),
        Some(explorer_gpui::domain::paths::join(
            &s(&fx.root.join("alps")),
            ""
        )),
        "Tab applied the highlighted suggestion"
    );
    // Nothing listed (an empty folder): Tab leaves the field.
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(fx
        .ws
        .read_with(cx, |ws, _| ws.address_suggestions().is_empty()));
    keys(cx, &fx, "tab");
    assert!(!focused(cx), "with nothing to apply, Tab moves on");
}

fn modal_open(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    fx.ws.read_with(cx, |ws, _| {
        ws.picker().is_some()
            || ws.theme_picker().is_some()
            || ws.option_picker().is_some()
            || ws.overlay().is_some()
    })
}

/// `Modal.svelte`'s `trapTab`: Tab and Shift+Tab inside a modal cycle among
/// its own controls and never leave it, so typing still reaches a picker's
/// field and Escape still closes the modal. Every `Modal`: Quick Open, the
/// palette and the dialogs (the theme and option pickers are none: see
/// `tab_leaves_the_theme_and_option_pickers`).
#[gpui_kit::test]
fn tab_stays_inside_every_modal(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let p = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let pane_or_bar_focused = |cx: &mut TestAppContext| {
        let (p, ws) = (p.clone(), fx.ws.clone());
        with_window(cx, &fx, move |w, cx| {
            p.read(cx).holds_focus(w, cx) || ws.read(cx).sidebar_handle().is_focused(w)
        })
    };
    // (modal, how it opens, a query typed after the walk and a row it lists)
    type Modal<'a> = (
        &'a str,
        &'a dyn Fn(&mut TestAppContext),
        Option<(&'a str, &'a str)>,
    );
    let modals: [Modal; 7] = [
        (
            "quick open",
            &|cx| keys(cx, &fx, "ctrl-p"),
            Some(("zeta", "zeta.md")),
        ),
        (
            "palette",
            &|cx| keys(cx, &fx, "ctrl-shift-p"),
            Some(("about", "About")),
        ),
        (
            "settings",
            &|cx| run(cx, &fx, CommandId::OpenSettings),
            None,
        ),
        (
            "keybindings",
            &|cx| run(cx, &fx, CommandId::OpenKeybindings),
            None,
        ),
        (
            "cheatsheet",
            &|cx| run(cx, &fx, CommandId::ShortcutCheatsheet),
            None,
        ),
        ("about", &|cx| run(cx, &fx, CommandId::About), None),
        ("plugins", &|cx| run(cx, &fx, CommandId::OpenPlugins), None),
    ];
    for (name, open, query) in modals {
        for key in ["tab", "shift-tab"] {
            open(cx);
            assert!(modal_open(cx, &fx), "{name} opened");
            for step in 0..8 {
                keys(cx, &fx, key);
                assert!(modal_open(cx, &fx), "{name} {key} {step}: still open");
                assert!(
                    !pane_or_bar_focused(cx),
                    "{name} {key} {step}: the keyboard left the modal"
                );
            }
            if let Some((typed, row)) = query {
                // Back on the field: the trap cycles through it.
                let mut found = false;
                for _ in 0..8 {
                    type_text(cx, &fx, typed);
                    cx.executor().advance_clock(Duration::from_millis(300));
                    settle(cx, &fx);
                    if quick_open_labels(cx, &fx).iter().any(|l| l.contains(row)) {
                        found = true;
                        break;
                    }
                    keys(cx, &fx, key);
                }
                assert!(found, "{name}: typing reached the field");
            }
            keys(cx, &fx, "escape");
            assert!(!modal_open(cx, &fx), "{name} {key}: Escape closed it");
        }
    }
}

/// Review round 5: `ThemePicker.svelte` and `OptionPicker.svelte` are no
/// `Modal`: no trap holds Tab, so it moves the keyboard on out of the
/// picker in the window's order, and the picker stays open (it closes on
/// Escape, Enter or a click outside, not on blur).
#[gpui_kit::test]
fn tab_leaves_the_theme_and_option_pickers(cx: &mut TestAppContext) {
    for (name, cmd) in [
        ("theme picker", CommandId::SwitchTheme),
        ("option picker", CommandId::SetTileSize),
    ] {
        for key in ["tab", "shift-tab"] {
            let fx = fixture(cx);
            run(cx, &fx, cmd);
            assert!(modal_open(cx, &fx), "{name} opened");
            let picker_focus = with_window(cx, &fx, |w, cx| w.focused(cx));
            let mut left = false;
            for _ in 0..4 {
                keys(cx, &fx, key);
                let now = with_window(cx, &fx, |w, cx| w.focused(cx));
                let p = fx.ws.read_with(cx, |ws, _| ws.active_pane());
                let ws = fx.ws.clone();
                if now != picker_focus
                    && with_window(cx, &fx, move |w, cx| {
                        p.read(cx).holds_focus(w, cx)
                            || ws.read(cx).sidebar_handle().is_focused(w)
                            || w.try_find("control-ring").is_some()
                    })
                {
                    left = true;
                    break;
                }
            }
            assert!(left, "{name} {key}: the keyboard left the picker");
            assert!(modal_open(cx, &fx), "{name} {key}: the picker stays open");
        }
    }
}

/// FP review round 2, finding 3 (the `when` audit): "Bookmark Current
/// Folder" is offered only while the folder is not bookmarked and "Remove
/// Current Bookmark" only while it is (`general-commands.ts`
/// `bookmarks.addCurrent` / `bookmarks.removeCurrent`).
#[gpui_kit::test]
fn the_bookmark_commands_follow_whether_the_folder_is_bookmarked(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let offered = |cx: &mut TestAppContext| {
        keys(cx, &fx, "ctrl-shift-p");
        type_text(cx, &fx, "bookmark");
        let rows = quick_open_labels(cx, &fx);
        keys(cx, &fx, "escape");
        (
            rows.iter().any(|r| r == "Bookmark Current Folder"),
            rows.iter().any(|r| r == "Remove Current Bookmark"),
        )
    };
    assert_eq!(offered(cx), (true, false), "not bookmarked");
    run(cx, &fx, CommandId::BookmarkCurrent);
    assert_eq!(offered(cx), (false, true), "bookmarked");
    run(cx, &fx, CommandId::RemoveCurrentBookmark);
    assert_eq!(offered(cx), (true, false), "removed again");
}

/// RN-7 / DV-TAB-1 (`keyboard-traversal.spec.ts`, `FilesSidebarView.svelte`):
/// the sidebar's section headers (`<button class="section-header">`) and
/// locations (`role="button" tabindex="0"`) are Tab stops in the page's
/// order, before the sidebar's resize handle, each drawing
/// `:focus-visible`'s ring. Enter on a location navigates to it; Enter on
/// a header folds its section. A pointer press on a location leaves the
/// keyboard on the list.
#[gpui_kit::test]
fn tab_reaches_the_sidebar_locations_and_enter_navigates(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::create_dir(fx.root.join("Documents")).unwrap();
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    keys(cx, &fx, "down");
    let ringed = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(fx.handle, |_, w, _| {
            w.try_find(id)
                .is_some_and(|_| w.within(id).try_find("control-ring").is_some())
        })
        .unwrap()
    };
    let handle = fx.ws.read_with(cx, |ws, _| ws.sidebar_handle().clone());
    let on_handle = |cx: &mut TestAppContext| with_window(cx, &fx, |w, _| handle.is_focused(w));
    let mut order = Vec::new();
    for _ in 0..60 {
        keys(cx, &fx, "tab");
        if ringed(cx, "side-header-Bookmarks") {
            order.push("header");
        } else if ringed(cx, "side-Bookmarks-1") {
            order.push("documents");
        } else if on_handle(cx) {
            order.push("handle");
            break;
        }
    }
    assert_eq!(
        order,
        ["header", "documents", "handle"],
        "the header, its locations, then the handle"
    );
    keys(cx, &fx, "shift-tab");
    let last_row = (0..12)
        .rev()
        .map(|i| format!("side-Bookmarks-{i}"))
        .find(|id| found(cx, &fx, id.as_str()).is_some())
        .unwrap();
    let back_in = with_window(cx, &fx, move |w, _| {
        let id = SharedString::from(last_row);
        w.within(id).try_find("control-ring").is_some()
    });
    assert!(back_in, "Shift+Tab walks back into the locations");
    for _ in 0..12 {
        if ringed(cx, "side-Bookmarks-1") {
            break;
        }
        keys(cx, &fx, "shift-tab");
    }
    keys(cx, &fx, "enter");
    assert_eq!(
        path(cx, &fx),
        s(&fx.root.join("Documents")),
        "Enter navigates"
    );
    // Back to the header: Enter folds the section, again unfolds it.
    for _ in 0..40 {
        if ringed(cx, "side-header-Bookmarks") {
            break;
        }
        keys(cx, &fx, "shift-tab");
    }
    assert!(
        ringed(cx, "side-header-Bookmarks"),
        "Shift+Tab reaches the header"
    );
    keys(cx, &fx, "enter");
    assert!(found(cx, &fx, "side-Bookmarks-0").is_none(), "folded");
    keys(cx, &fx, "enter");
    assert!(found(cx, &fx, "side-Bookmarks-0").is_some(), "unfolded");
    // A pointer press navigates and leaves the keyboard on the list.
    run(cx, &fx, CommandId::GoUp);
    with_window(cx, &fx, |w, cx| w.click("side-Bookmarks-1", cx));
    settle(cx, &fx);
    assert_eq!(path(cx, &fx), s(&fx.root.join("Documents")));
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    assert!(
        with_window(cx, &fx, |w, cx| pane.read(cx).holds_focus(w, cx)),
        "the press left the keyboard with the pane"
    );
}

#[gpui_kit::test]
fn sidebar_system_folders_and_bookmarks_navigate(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::create_dir(fx.root.join("Downloads")).unwrap();
    select(cx, &fx, "b");
    keys(cx, &fx, "enter");
    with_window(cx, &fx, |w, cx| w.click("side-Bookmarks-0", cx));
    settle(cx, &fx);
    assert_eq!(
        path(cx, &fx),
        s(&fx.root.join("Downloads")),
        "the first row is Downloads: the WebView has no Home row"
    );
    run(cx, &fx, CommandId::GoUp);
    // Bookmark alpha through the palette command, then follow the new row.
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    run(cx, &fx, CommandId::BookmarkCurrent);
    run(cx, &fx, CommandId::GoUp);
    let bookmarked = cx.update(|cx| {
        AppState::get(cx)
            .store
            .is_bookmarked(&s(&fx.root.join("alpha")))
    });
    assert!(bookmarked);
}

#[gpui_kit::test]
fn close_surface_closes_pane_then_tab(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-t");
    keys(cx, &fx, "ctrl-shift-d");
    keys(cx, &fx, "ctrl-w");
    let panes = fx
        .ws
        .read_with(cx, |ws, _| ws.workspace().active_tab().panes().len());
    assert_eq!(
        (tab_count(cx, &fx), panes),
        (2, 1),
        "Ctrl+W closes the split pane first"
    );
    keys(cx, &fx, "ctrl-w");
    assert_eq!(tab_count(cx, &fx), 1, "then the tab");
}

// APFS rejects non-UTF-8 names (EILSEQ), so there is no such file.
#[cfg(all(unix, not(target_os = "macos")))]
#[gpui_kit::test]
fn non_utf8_names_keep_their_identity_through_copy_and_delete(cx: &mut TestAppContext) {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let fx = fixture(cx);
    cx.executor().allow_parking();
    let raw = fx.root.join(OsStr::from_bytes(b"bad\xffname.txt"));
    fs::write(&raw, "raw").unwrap();
    keys(cx, &fx, "f5");
    let id = entry_id(&raw);
    with_window(cx, &fx, |w, cx| w.click(id.clone(), cx));
    settle(cx, &fx);
    keys(cx, &fx, "ctrl-c");
    keys(cx, &fx, "ctrl-v");
    let copy = fx.root.join(OsStr::from_bytes(b"bad\xffname - Copy.txt"));
    assert_eq!(
        fs::read_to_string(&copy).unwrap(),
        "raw",
        "the copy keeps the exact bytes"
    );
    with_window(cx, &fx, |w, cx| w.click(id.clone(), cx));
    settle(cx, &fx);
    keys(cx, &fx, "shift-delete");
    press(cx, &fx, "enter");
    let gone = raw.clone();
    wait_for(cx, &fx, "the delete", move |_, _| !gone.exists());
    assert!(
        !raw.exists(),
        "delete removed the original, not a lossy namesake"
    );
    assert!(copy.exists());
}

#[gpui_kit::test]
fn inline_edits_survive_the_window_losing_focus(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "f2");
    type_text(cx, &fx, "draft");
    gpui_kit::VisualTestContext::from_window(fx.handle, cx).deactivate_window();
    settle(cx, &fx);
    let still_editing = pane(cx, &fx, |st| st.edit.is_some());
    assert!(
        still_editing,
        "switching to another app keeps the rename open"
    );
    assert!(fx.root.join("notes.txt").exists(), "and does not commit it");
}

#[gpui_kit::test]
fn quick_open_path_queries_navigate_directly(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-p");
    type_text(cx, &fx, "~/beta");
    press(cx, &fx, "enter");
    assert_eq!(path(cx, &fx), s(&fx.root.join("beta")), "~ expands to home");
    keys(cx, &fx, "ctrl-p");
    type_text(cx, &fx, &s(&fx.root.join("alpha")));
    press(cx, &fx, "enter");
    assert_eq!(path(cx, &fx), s(&fx.root.join("alpha")));
}

#[gpui_kit::test]
fn filter_selection_follows_the_query(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-f");
    type_text(cx, &fx, "ta");
    assert_eq!(selected(cx, &fx), ["beta"], "first match selected");
    type_text(cx, &fx, "qq");
    assert!(
        selected(cx, &fx).is_empty(),
        "no match clears the selection"
    );
}

// ── Visual polish: bounds ──────────────────────────────────────────────────
//
// Headless tests once passed while rows were sized to their content instead
// of spanning the list (crate CLAUDE.md § Visual polish). These assert the
// geometry the WebView has: rows span their container, columns line up.

fn find_bounds(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) -> Bounds<Pixels> {
    let id = id.into();
    with_window(cx, fx, move |w, _| w.find(id).bounds())
}

/// Texts painted inside the element with id `id`.
fn texts_in(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Vec<String> {
    let want = ElementId::from(SharedString::from(id.to_string()));
    with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| t.text().to_string())
            .collect()
    })
}

fn near(a: Pixels, b: Pixels, tolerance: f32) -> bool {
    (f32::from(a) - f32::from(b)).abs() <= tolerance
}

#[gpui_kit::test]
fn details_rows_span_the_grid_and_cells_sit_under_their_headers(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let grid = find_bounds(cx, &fx, "details-grid");
    let header = find_bounds(cx, &fx, "details-header");
    let notes = fx.root.join("notes.txt");
    let alpha = fx.root.join("alpha");
    for p in [&notes, &alpha] {
        let row = find_bounds(cx, &fx, entry_id(p));
        assert!(
            near(row.left(), grid.left(), 0.5) && near(row.right(), grid.right(), 0.5),
            "{p:?} row spans the grid: {row:?} vs {grid:?}"
        );
        assert!(near(row.size.height, px(32.), 0.5), "32px rows");
    }
    assert!(near(header.left(), grid.left(), 0.5) && near(header.right(), grid.right(), 0.5));
    // Six uppercase headers, in the WebView's order.
    assert_eq!(
        texts_in(cx, &fx, "details-header"),
        [
            "NAME",
            "DATE MODIFIED",
            "TYPE",
            "SIZE",
            "LENGTH",
            "RESOLUTION"
        ]
    );
    // Header cells abut; each row's date cell starts under its header
    // (offset only by the row's 3px selection border).
    let cells: Vec<Bounds<Pixels>> = (0..6)
        .map(|i| find_bounds(cx, &fx, SharedString::from(format!("col-cell-{i}"))))
        .collect();
    for pair in cells.windows(2) {
        assert!(near(pair[0].right(), pair[1].left(), 0.5), "{pair:?}");
    }
    let date = find_bounds(cx, &fx, SharedString::from(format!("date-{}", s(&notes))));
    assert!(
        near(date.left(), cells[1].left(), 3.5),
        "date cell {date:?} under its header {:?}",
        cells[1]
    );
    // Folders show a dash for Size; every row shows one for Resolution.
    let folder = texts_in(cx, &fx, &entry_id(&alpha));
    assert_eq!(
        folder.iter().filter(|t| *t == "\u{2014}").count(),
        2,
        "folder size and resolution are dashes: {folder:?}"
    );
    let file = texts_in(cx, &fx, &entry_id(&notes));
    assert!(file.contains(&"5 bytes".to_string()), "{file:?}");
    assert_eq!(file.last().map(String::as_str), Some("\u{2014}"));
}

#[gpui_kit::test]
fn a_narrow_details_view_scrolls_sideways_instead_of_clipping(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    let scroller = find_bounds(cx, &fx, "details-scroll");
    let grid = find_bounds(cx, &fx, "details-grid");
    assert!(
        grid.size.width > scroller.size.width,
        "the 1200px window is narrower than the grid: {grid:?} in {scroller:?}"
    );
    let last = SharedString::from("col-cell-5");
    assert!(find_bounds(cx, &fx, last.clone()).right() > scroller.right());
    // A vertical wheel must not move the grid sideways.
    let before = find_bounds(cx, &fx, last.clone()).left();
    with_window(cx, &fx, |w, cx| {
        w.scroll(
            "details-scroll",
            ScrollDelta::Pixels(point(px(0.), px(-200.))),
            cx,
        )
    });
    settle(cx, &fx);
    assert_eq!(find_bounds(cx, &fx, last.clone()).left(), before);
    // A horizontal one brings the last column fully into view.
    with_window(cx, &fx, |w, cx| {
        w.scroll(
            "details-scroll",
            ScrollDelta::Pixels(point(px(-2000.), px(0.))),
            cx,
        )
    });
    settle(cx, &fx);
    let cell = find_bounds(cx, &fx, last);
    assert!(
        cell.right() <= scroller.right() + px(0.5) && cell.left() >= scroller.left(),
        "Resolution {cell:?} is reachable inside {scroller:?}"
    );
}

#[gpui_kit::test]
fn palette_box_rows_and_backdrop_match_the_webview_geometry(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-p");
    let backdrop = find_bounds(cx, &fx, "picker-backdrop");
    let window = with_window(cx, &fx, |w, _| w.viewport_size());
    assert!(
        near(backdrop.size.width, window.width, 0.5)
            && near(backdrop.size.height, window.height, 0.5),
        "the backdrop dims the whole window: {backdrop:?}"
    );
    let picker = find_bounds(cx, &fx, "picker");
    assert!(near(picker.size.width, px(600.), 0.5), "{picker:?}");
    assert!(
        near(picker.top(), window.height * 0.15, 1.0),
        "15vh from the top: {picker:?}"
    );
    assert!(
        near(picker.center().x, window.width / 2., 1.0),
        "centred: {picker:?}"
    );
    let rows: Vec<_> = with_window(cx, &fx, |w, _| {
        (0..6usize)
            .map_while(|i| w.try_find(("picker-item", i)))
            .collect()
    });
    assert!(rows.len() > 3, "the palette lists commands");
    let first = rows[0].bounds();
    // The list has 8px padding inside the box's 1px stroke; every command
    // overflows it, so its right side also keeps the 8px scrollbar gutter
    // (`PX2-N6`).
    assert!(
        near(first.left(), picker.left() + px(9.), 0.5)
            && near(first.right(), picker.right() - px(17.), 0.5),
        "rows span the list: {first:?} in {picker:?}"
    );
    for pair in rows.windows(2) {
        let (a, b) = (pair[0].bounds(), pair[1].bounds());
        assert_eq!((a.left(), a.size.width), (b.left(), b.size.width));
    }
    let footer = texts_in(cx, &fx, "picker-footer");
    for hint in ["Navigate", "Execute", "Close"] {
        assert!(footer.iter().any(|t| t == hint), "{hint} in {footer:?}");
    }
}

/// PX-H11 (`FilesSidebarView.svelte:646-670`): a `.nav-item` is
/// `min-height: 34px` (its 7px padding and line fit inside) in a list with
/// `gap: 1px`, so rows step 35px at any zoom, 52.5 at 150% and 49 at 140%,
/// where WebKit lays them out unrounded. The parity run of 2026-12-10 (`preview-bottom-zoom150`) found
/// the shell's rows about 1px a row lower at 150%.
#[gpui_kit::test]
fn sidebar_rows_step_35px_at_fractional_zooms(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for zoom in [100f32, 140., 150.] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        settle(cx, &fx);
        let rows: Vec<_> = (0..)
            .map_while(|i| {
                with_window(cx, &fx, |w, _| {
                    w.try_find(format!("side-Bookmarks-{i}"))
                        .map(|e| e.bounds())
                })
            })
            .collect();
        assert!(rows.len() >= 4, "{zoom}%: {} rows", rows.len());
        let n = rows.len() - 1;
        let pitch = f32::from(rows[n].top() - rows[0].top()) / n as f32;
        assert!(
            (pitch - 35. * zoom / 100.).abs() <= 0.5 / n as f32 + 0.01,
            "{zoom}%: rows step {pitch}px over {n}, CSS 35px a row"
        );
        // Every row on that grid, not just the average: the parity capture
        // (narrow-list, 140%) found rows 1px off it here and there.
        let off: Vec<f32> = rows
            .iter()
            .enumerate()
            .map(|(k, r)| f32::from(r.top() - rows[0].top()) - k as f32 * 35. * zoom / 100.)
            .collect();
        assert!(
            off.iter().all(|o| o.abs() <= 0.5),
            "{zoom}%: rows off the 35px grid by {off:?}"
        );
        with_window(cx, &fx, |w, _| {
            use common::layout::{self, Axis, Rect, Role};
            let sidebar = Rect::of(w.find("sidebar").bounds());
            let surface = layout::collect(w, "sidebar", &["sidebar"], sidebar, Axis::Y, |id| {
                (id.starts_with("side-Bookmarks-") || id.starts_with("side-Recent-"))
                    .then_some(Role::Item)
            });
            layout::assert_clean(&surface, &format!("sidebar at {zoom}%"));
        });
    }
}

/// PIX-3(k), parity sidebar-zoom150: on a 1x display (the cage's) the
/// shell's rows stepped 52.0px at 150%, not 52.5: its 1.5px gap snapped to
/// one device pixel. And `<button class="section-header">` sets its 11px
/// caption on a `normal` line (UA `line-height: normal`): WebKit, headless,
/// puts the first row 30 / 41.4 / 44 px under the sidebar's top at
/// 100 / 140 / 150% (header 26 / 35.8 / 38 tall), where the shell's 1.5
/// line put it 2.5-5px lower.
#[gpui_kit::test]
fn sidebar_rows_sit_where_webkit_puts_them_on_a_1x_display(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.simulate_window_scale_factor_change(fx.handle, 1.0);
    for (zoom, first) in [(100f32, 30.), (140., 41.375), (150., 44.)] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        settle(cx, &fx);
        let sidebar = find_bounds(cx, &fx, "sidebar");
        let rows: Vec<_> = (0..)
            .map_while(|i| {
                with_window(cx, &fx, |w, _| {
                    w.try_find(format!("side-Bookmarks-{i}"))
                        .map(|e| e.bounds())
                })
            })
            .collect();
        assert!(rows.len() >= 4, "{zoom}%: {} rows", rows.len());
        let top = f32::from(rows[0].top() - sidebar.top());
        assert!(
            (top - first).abs() <= 0.6,
            "{zoom}%: the first row {top}px under the sidebar's top, WebKit's {first}"
        );
        let want = 35. * zoom / 100.;
        for (k, r) in rows.iter().enumerate() {
            let y = f32::from(r.top() - rows[0].top());
            assert!(
                (y - want * k as f32).abs() <= 0.6,
                "{zoom}%: row {k} at +{y}px, WebKit's +{}",
                want * k as f32
            );
        }
        with_window(cx, &fx, |w, _| {
            use common::layout::{self, Axis, Rect, Role};
            let sidebar = Rect::of(w.find("sidebar").bounds());
            let surface = layout::collect(w, "sidebar", &["sidebar"], sidebar, Axis::Y, |id| {
                (id.starts_with("side-Bookmarks-")
                    || id.starts_with("side-Recent-")
                    || id.starts_with("side-header-"))
                .then_some(Role::Item)
            });
            layout::assert_clean(&surface, &format!("1x sidebar at {zoom}%"));
        });
    }
}

#[gpui_kit::test]
fn sidebar_rows_span_it_and_sections_collapse(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let sidebar = find_bounds(cx, &fx, "sidebar");
    assert!(near(sidebar.size.width, px(240.), 0.5), "{sidebar:?}");
    let labels = texts_in(cx, &fx, "sidebar");
    assert!(
        !labels.iter().any(|t| t == "Home"),
        "no Home row: {labels:?}"
    );
    assert_eq!(labels.first().map(String::as_str), Some("BOOKMARKS"));
    assert_eq!(labels.get(1).map(String::as_str), Some("Downloads"));
    let first = find_bounds(cx, &fx, "side-Bookmarks-0");
    let second = find_bounds(cx, &fx, "side-Bookmarks-1");
    assert!(
        near(first.size.height, px(34.), 0.5),
        "34px rows: {first:?}"
    );
    assert_eq!(
        (first.left(), first.size.width),
        (second.left(), second.size.width)
    );
    // Section padding (4px) and list indent (4px). The edge rule is drawn
    // over the sidebar's last pixel (`default.css`: an inset shadow), so it
    // takes no room.
    assert!(
        near(first.left(), sidebar.left() + px(8.), 0.5)
            && near(first.right(), sidebar.right() - px(4.), 0.5),
        "rows span the sidebar: {first:?} in {sidebar:?}"
    );
    // Opening a file lists its folder under Recent.
    fs::write(fx.root.join("alpha/a.txt"), "x").unwrap();
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    let labels = texts_in(cx, &fx, "sidebar");
    let recent = labels
        .iter()
        .position(|t| t == "RECENT")
        .expect("Recent section");
    assert_eq!(labels.get(recent + 1).map(String::as_str), Some("alpha"));
    // The header's chevron collapses and restores its section.
    with_window(cx, &fx, |w, cx| w.click("side-header-Bookmarks", cx));
    settle(cx, &fx);
    assert!(with_window(cx, &fx, |w, _| w
        .try_find("side-Bookmarks-0")
        .is_none()));
    assert!(texts_in(cx, &fx, "sidebar").contains(&"alpha".to_string()));
    with_window(cx, &fx, |w, cx| w.click("side-header-Bookmarks", cx));
    settle(cx, &fx);
    assert!(with_window(cx, &fx, |w, _| w
        .try_find("side-Bookmarks-0")
        .is_some()));
}

#[gpui_kit::test]
fn the_title_bar_holds_the_tab_strip_above_the_navigation(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    if cfg!(target_os = "macos") {
        return; // the native title bar; tabs appear from two (see above)
    }
    let tab = find_bounds(cx, &fx, ("tab", 0usize));
    let row = find_bounds(cx, &fx, "title-row");
    assert!(
        near(row.size.height, px(38.), 0.5),
        "38px title bar: {row:?}"
    );
    assert!(near(tab.size.height, px(30.), 0.5), "30px tabs: {tab:?}");
    assert!(
        near(tab.bottom(), row.bottom() - px(1.), 0.5),
        "tabs sit on the strip's floor, a row above the bar's base line"
    );
    let nav = find_bounds(cx, &fx, "sidebar");
    assert!(
        nav.top() >= row.bottom(),
        "content starts below the title bar"
    );
    assert!(
        texts_in(cx, &fx, "title-row")
            .iter()
            .any(|t| t == explorer_gpui::domain::paths::basename(&s(&fx.root))),
        "the tab is titled with its folder"
    );
}

/// A path typed into Quick Open is stat'ed off the UI thread (a typed path
/// can sit on a stalled mount); it still opens once the stat lands (A:098).
#[gpui_kit::test]
fn a_path_typed_into_quick_open_is_checked_off_the_ui_thread(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let target = fx.root.join("alpha");
    keys(cx, &fx, "ctrl-p");
    type_text(cx, &fx, &s(&target));
    cx.update_window(fx.handle, |_, w, cx| w.press("enter", cx))
        .unwrap();
    assert_eq!(
        path(cx, &fx),
        s(&fx.root),
        "the key handler stat'ed the typed path on the UI thread"
    );
    settle(cx, &fx);
    assert_eq!(path(cx, &fx), s(&target));
}

/// A system folder row (Downloads, Music…) can be removed from Bookmarks,
/// the choice persists in the store, and the Bookmarks header's menu
/// restores the defaults (`e43a66cee`, A:104).
#[gpui_kit::test]
fn system_folders_can_be_removed_from_bookmarks_and_restored(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let first_row =
        |cx: &mut TestAppContext| texts_in(cx, &fx, "side-Bookmarks-0").into_iter().next();
    assert_eq!(first_row(cx).as_deref(), Some("Downloads"));
    with_window(cx, &fx, |w, cx| w.right_click("side-Bookmarks-0", cx));
    settle(cx, &fx);
    with_window(cx, &fx, |w, cx| w.within("popup-menu").click(0usize, cx));
    settle(cx, &fx);
    assert_eq!(
        first_row(cx).as_deref(),
        Some("Documents"),
        "Downloads left the sidebar"
    );
    let hidden = cx.update(|cx| AppState::get(cx).store.hidden_system_folders.clone());
    assert_eq!(hidden, ["Downloads"], "and stays hidden across restarts");

    with_window(cx, &fx, |w, cx| w.right_click("side-header-Bookmarks", cx));
    settle(cx, &fx);
    with_window(cx, &fx, |w, cx| w.within("popup-menu").click(0usize, cx));
    settle(cx, &fx);
    assert_eq!(
        first_row(cx).as_deref(),
        Some("Downloads"),
        "Restore default folders brings it back"
    );
}

/// "About" from the palette (`about-command.spec.ts`): the version and the
/// environment facts as label/value pairs; Escape, Close and a click outside
/// dismiss it, and it reopens.
#[gpui_kit::test]
fn about_shows_the_running_version_and_environment_and_dismisses(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let about_open =
        |cx: &mut TestAppContext| with_window(cx, &fx, |w, _| w.try_find("about").is_some());
    let open_from_palette = |cx: &mut TestAppContext| {
        keys(cx, &fx, "ctrl-shift-p");
        type_text(cx, &fx, "About");
        assert_eq!(
            quick_open_labels(cx, &fx).first().map(String::as_str),
            Some("About")
        );
        press(cx, &fx, "enter");
    };
    open_from_palette(cx);
    assert!(about_open(cx));
    let version = format!("Version {}", explorer_gpui::ui::about::VERSION);
    assert!(texts_in(cx, &fx, "about").contains(&version));
    let labels: Vec<String> = fx.ws.read_with(cx, |ws, cx| match ws.overlay() {
        Some(ui::workspace::Overlay::About(v)) => v
            .read(cx)
            .environment()
            .map(|f| f.iter().map(|(l, _)| l.clone()).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    });
    assert!(labels.contains(&"OS".to_string()), "{labels:?}");
    assert!(texts_in(cx, &fx, "about-environment").contains(&"OS".to_string()));
    press(cx, &fx, "escape");
    assert!(!about_open(cx));
    open_from_palette(cx);
    with_window(cx, &fx, |w, cx| w.click("about-close", cx));
    settle(cx, &fx);
    assert!(!about_open(cx));
    open_from_palette(cx);
    with_window(cx, &fx, |w, cx| {
        // A press and release on the backdrop, outside the card.
        let p = point(px(300.), px(200.));
        w.drag(p, p, cx)
    });
    settle(cx, &fx);
    assert!(!about_open(cx));
}

/// Palette synonyms (`palette-synonyms.spec.ts`, #1247): "hotkeys" finds
/// Keyboard Shortcuts.
#[gpui_kit::test]
fn a_palette_synonym_finds_the_keyboard_shortcuts_command(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-p");
    type_text(cx, &fx, "hotkeys");
    assert!(
        quick_open_labels(cx, &fx).contains(&"Keyboard Shortcuts".to_string()),
        "{:?}",
        quick_open_labels(cx, &fx)
    );
}

/// The Recent header's menu chooses how many recent locations are listed
/// (`recent-count-menu.spec.ts`, #1661) and saves the shared setting.
#[gpui_kit::test]
fn the_recent_header_menu_changes_how_many_recents_are_listed(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let dirs: Vec<String> = (0..8)
        .map(|i| {
            let d = fx.root.join(format!("r{i}"));
            fs::create_dir(&d).unwrap();
            s(&d)
        })
        .collect();
    let now = AppState::now_ms();
    cx.update(|cx| {
        AppState::update_store(cx, |st| {
            for (i, d) in dirs.iter().enumerate() {
                st.record_access(d, now - (i as i64 + 1) * 60_000);
            }
        })
    });
    settle(cx, &fx);
    assert_eq!(sidebar_recent(cx).len(), 6, "the default count");
    // Menu rows: the label, then 3, 5, 6 (current), 10, 15, 20.
    with_window(cx, &fx, |w, cx| w.right_click("side-header-Recent", cx));
    settle(cx, &fx);
    with_window(cx, &fx, |w, cx| w.within("popup-menu").click(1usize, cx));
    settle(cx, &fx);
    assert_eq!(sidebar_recent(cx), ["r0", "r1", "r2"], "the newest three");
    with_window(cx, &fx, |w, cx| w.right_click("side-header-Recent", cx));
    settle(cx, &fx);
    // Now 3, 5, 10, 15, 20: 10 is the fourth choice.
    with_window(cx, &fx, |w, cx| w.within("popup-menu").click(3usize, cx));
    settle(cx, &fx);
    assert_eq!(sidebar_recent(cx).len(), 8, "all eight");
    assert_eq!(
        cx.read(|cx| AppState::get(cx).settings.recent_items_count),
        10
    );
}

/// Cut entries are ghosted like hidden ones while they wait for a paste: the
/// icon fades and the name quiets (`92c38331d`, every view paints from the
/// same row ghost). A copy is not ghosted.
#[gpui_kit::test]
fn cut_entries_are_ghosted_and_copies_are_not(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let notes = s(&fx.root.join("notes.txt"));
    let ghost = |cx: &mut TestAppContext, p: &str| {
        let p = p.to_string();
        fx.ws
            .read_with(cx, |ws, cx| ws.active_pane().read(cx).ghost(&p, cx))
            .expect("row listed")
    };
    assert_eq!(ghost(cx, &notes).icon_opacity, 1.0);
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-x");
    let cut = ghost(cx, &notes);
    assert!(
        cut.icon_opacity < 1.0 && cut.quiet_name,
        "cut entry ghosted: {cut:?}"
    );
    assert_eq!(
        ghost(cx, &s(&fx.root.join("zeta.md"))).icon_opacity,
        1.0,
        "only the cut entry"
    );
    keys(cx, &fx, "ctrl-c");
    assert!(!ghost(cx, &notes).quiet_name, "a copy is not ghosted");
}

/// Runs `f` and paints, without running tasks: work handed to the
/// background executor is still pending afterwards.
fn unsettled(
    cx: &mut TestAppContext,
    fx: &Fixture,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App),
) {
    cx.update_window(fx.handle, |_, w, cx| f(w, cx)).unwrap();
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
}

type Toasts = Rc<std::cell::RefCell<Vec<(ToastKind, String)>>>;

/// Records the toasts the active pane raises from now on.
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

/// A create still running when the user cancels and opens another editor
/// lands without touching that editor: its draft survives, and its own
/// Enter commits while the first create is still on the disk.
#[gpui_kit::test]
fn a_late_create_result_leaves_the_next_editor_alone(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-n");
    type_text(cx, &fx, "first");
    unsettled(cx, &fx, |w, cx| w.press("enter", cx));
    unsettled(cx, &fx, |w, cx| w.press("escape", cx));
    unsettled(cx, &fx, |w, cx| w.press("ctrl-shift-n", cx));
    unsettled(cx, &fx, |w, cx| w.input("second", cx));
    assert!(
        !fx.root.join("first").exists(),
        "the first create is pending"
    );
    settle(cx, &fx);
    assert!(fx.root.join("first").is_dir(), "the first create landed");
    assert!(
        pane(cx, &fx, |st| st.edit.is_some()),
        "the second editor is still open"
    );
    press(cx, &fx, "enter");
    assert!(
        fx.root.join("second").is_dir(),
        "and kept its draft \"second\""
    );
    assert_eq!(selected(cx, &fx), ["second"]);

    // Enter in a new editor while an earlier commit runs commits it too.
    keys(cx, &fx, "ctrl-shift-n");
    type_text(cx, &fx, "third");
    unsettled(cx, &fx, |w, cx| w.press("enter", cx));
    unsettled(cx, &fx, |w, cx| w.press("escape", cx));
    unsettled(cx, &fx, |w, cx| w.press("ctrl-shift-n", cx));
    unsettled(cx, &fx, |w, cx| w.input("fourth", cx));
    unsettled(cx, &fx, |w, cx| w.press("enter", cx));
    settle(cx, &fx);
    assert!(fx.root.join("third").is_dir() && fx.root.join("fourth").is_dir());
    assert!(pane(cx, &fx, |st| st.edit.is_none()), "both editors closed");
    assert_eq!(selected(cx, &fx), ["fourth"]);
}

/// The open folder vanishing while an inline rename is open moves the pane
/// to the nearest ancestor and gives the keyboard back to the list; a
/// rename that fails after its editor closed still reports why.
#[gpui_kit::test]
fn a_folder_vanishing_under_an_inline_edit_keeps_the_keyboard(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let deep = fx.root.join("alpha/deep");
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("x.txt"), "x").unwrap();
    keys(cx, &fx, "ctrl-l");
    type_text(cx, &fx, &s(&deep));
    press(cx, &fx, "enter");
    select(cx, &fx, "x");
    keys(cx, &fx, "f2");
    assert!(pane(cx, &fx, |st| st.edit.is_some()));
    fs::remove_dir_all(fx.root.join("alpha")).unwrap();
    fx.watcher.changed(&deep);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert_eq!(path(cx, &fx), s(&fx.root));
    select(cx, &fx, "z");
    assert_eq!(selected(cx, &fx), ["zeta.md"], "type-ahead still works");

    let toasts = record_toasts(cx, &fx);
    keys(cx, &fx, "f2");
    type_text(cx, &fx, "renamed");
    unsettled(cx, &fx, |w, cx| w.press("enter", cx));
    unsettled(cx, &fx, |w, cx| w.press("escape", cx));
    fs::remove_file(fx.root.join("zeta.md")).unwrap();
    settle(cx, &fx);
    assert!(
        toasts
            .borrow()
            .iter()
            .any(|(k, m)| *k == ToastKind::Error && m.starts_with("Rename failed")),
        "the failure is reported: {:?}",
        toasts.borrow()
    );
}

/// #711 (L:711): with the suggestions for a typed folder showing and none
/// chosen, Enter opens the typed folder, not the first suggestion; Tab
/// still completes the first one (`280173c3b`, as #711 kept it).
#[gpui_kit::test]
fn address_enter_with_suggestions_showing_opens_the_typed_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let suggestions = |cx: &mut TestAppContext| {
        fx.ws
            .read_with(cx, |ws, _| ws.address_suggestions().to_vec())
    };
    let value = |cx: &mut TestAppContext| {
        fx.ws
            .read_with(cx, |ws, cx| ws.address_field(cx).map(|(v, _)| v))
    };
    fx.ws.update(cx, |ws, cx| {
        ws.navigate_active(&s(&fx.root.join("alpha")), cx)
    });
    settle(cx, &fx);
    keys(cx, &fx, "ctrl-l");
    type_text(
        cx,
        &fx,
        &explorer_gpui::domain::paths::join(&s(&fx.root), ""),
    );
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert_eq!(
        suggestions(cx),
        [s(&fx.root.join("alpha")), s(&fx.root.join("beta"))],
        "the dropdown shows"
    );
    press(cx, &fx, "enter");
    assert_eq!(path(cx, &fx), s(&fx.root), "Enter opened what was typed");

    keys(cx, &fx, "ctrl-l");
    type_text(
        cx,
        &fx,
        &explorer_gpui::domain::paths::join(&s(&fx.root), ""),
    );
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    keys(cx, &fx, "tab");
    assert_eq!(
        value(cx),
        Some(explorer_gpui::domain::paths::join(
            &s(&fx.root.join("alpha")),
            ""
        )),
        "Tab completed the first suggestion"
    );
}

/// Typing after picking a suggestion drops the highlight at once, so a
/// quick Enter opens what was typed, not the earlier pick; Escape closes
/// the dropdown for good, even with a listing still pending.
#[gpui_kit::test]
fn address_enter_opens_what_was_typed_and_escape_keeps_suggestions_closed(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let suggestions = |cx: &mut TestAppContext| {
        fx.ws
            .read_with(cx, |ws, _| ws.address_suggestions().to_vec())
    };
    keys(cx, &fx, "ctrl-l");
    type_text(
        cx,
        &fx,
        &explorer_gpui::domain::paths::join(&s(&fx.root), ""),
    );
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert_eq!(suggestions(cx)[0], s(&fx.root.join("alpha")));
    keys(cx, &fx, "down");
    type_text(cx, &fx, "beta");
    press(cx, &fx, "enter");
    assert_eq!(
        path(cx, &fx),
        s(&fx.root.join("beta")),
        "not the stale pick"
    );

    keys(cx, &fx, "ctrl-l");
    type_text(
        cx,
        &fx,
        &explorer_gpui::domain::paths::join(&s(&fx.root), ""),
    );
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    type_text(cx, &fx, "a");
    keys(cx, &fx, "escape");
    assert!(suggestions(cx).is_empty());
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(
        suggestions(cx).is_empty(),
        "the pending listing stays closed"
    );
}

/// Quick Open keeps the highlighted row index the user moved to: the history
/// prune that runs on open does not reset it, and neither does the debounced
/// walk landing with more results (`clampSelection`; the row under it may
/// change, as in the WebView).
#[gpui_kit::test]
fn quick_open_keeps_the_highlight_when_results_land(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("alpha/one.txt"), "x").unwrap();
    fs::write(fx.root.join("beta/two.txt"), "x").unwrap();
    for (dir, file) in [("a", "o"), ("b", "t")] {
        select(cx, &fx, dir);
        keys(cx, &fx, "enter");
        select(cx, &fx, file);
        keys(cx, &fx, "enter");
        run(cx, &fx, CommandId::GoUp);
    }
    // two.txt vanished: the prune on open drops it from above the
    // highlighted row.
    fs::remove_file(fx.root.join("beta/two.txt")).unwrap();
    for key in ["ctrl-p", "down", "down"] {
        unsettled(cx, &fx, |w, cx| w.press(key, cx));
    }
    let labels = quick_open_labels(cx, &fx);
    let gone = labels.iter().position(|l| l == "two.txt");
    assert!(
        gone.is_some_and(|g| g < 2) && labels.len() > 3,
        "two.txt is listed above the pick: {labels:?}"
    );
    assert_eq!(picker_selected(cx, &fx), 2);
    settle(cx, &fx);
    assert!(!quick_open_labels(cx, &fx).contains(&"two.txt".to_string()));
    assert_eq!(picker_selected(cx, &fx), 2, "the prune on open kept it");
    press(cx, &fx, "escape");

    cx.executor().allow_parking();
    keys(cx, &fx, "ctrl-p");
    type_text(cx, &fx, "t");
    keys(cx, &fx, "down");
    let before = quick_open_labels(cx, &fx);
    assert_eq!(picker_selected(cx, &fx), 1);
    cx.executor().advance_clock(Duration::from_millis(200));
    wait_for(cx, &fx, "the walk", |cx, fx| {
        quick_open_labels(cx, fx) != before
    });
    assert_eq!(picker_selected(cx, &fx), 1, "the walk landing kept it");
}

/// A drop from another application copies: the platform does not report
/// the keyboard state of a drag that started elsewhere (on Wayland the
/// window never sees Ctrl), so a move would be a guess that could lose the
/// user's original. Stale modifier state does not change this.
#[gpui_kit::test]
fn a_drop_from_another_application_copies(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let outside = tempfile::tempdir().unwrap();
    let source = explorer_gpui::domain::wire::canonicalize(outside.path())
        .unwrap()
        .join("ext.txt");
    fs::write(&source, "ext").unwrap();
    let pane_bounds = find_bounds(cx, &fx, "pane-1");
    let position = point(pane_bounds.center().x, pane_bounds.bottom() - px(20.));
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_modifiers_change(gpui_kit::Modifiers::none());
    vcx.simulate_event(gpui_kit::FileDropEvent::Entered {
        position,
        paths: gpui_kit::ExternalPaths([source.clone()].into_iter().collect()),
    });
    vcx.simulate_event(gpui_kit::FileDropEvent::Submit { position });
    settle(cx, &fx);
    assert_eq!(
        fs::read_to_string(fx.root.join("ext.txt")).ok().as_deref(),
        Some("ext"),
        "dropped in"
    );
    assert!(source.is_file(), "the other application's file stays");
}

// ── Toasts and the notice banner ──────────────────────────────────────────

fn window_size(cx: &mut TestAppContext, fx: &Fixture) -> gpui_kit::Size<Pixels> {
    with_window(cx, fx, |w, _| w.viewport_size())
}

fn all_texts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    with_window(cx, fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible())
            .map(|t| t.text().to_string())
            .collect()
    })
}

/// `ToastOverlay.svelte`: Copy shows an accent clipboard pill 16px inside
/// the bottom-right corner that says how to paste; a Cut replaces it; it
/// leaves after 3 seconds.
#[gpui_kit::test]
fn clipboard_toasts_show_bottom_right_replace_each_other_and_expire(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "no");
    keys(cx, &fx, "ctrl-c");
    let toasts = find_bounds(cx, &fx, "toasts");
    let win = window_size(cx, &fx);
    assert_eq!(toasts.right(), win.width - px(16.), "16px from the right");
    assert_eq!(
        toasts.bottom(),
        win.height - px(16.),
        "16px from the bottom"
    );
    assert!(
        all_texts(cx, &fx).contains(&"Copied: notes.txt \u{2014} Ctrl+V to paste".to_string()),
        "{:?}",
        all_texts(cx, &fx)
    );
    // A pill: 11px x 1.5 between 8px padding and a 1px stroke.
    assert!(
        (f32::from(toasts.size.height) - (16.5 + 18.)).abs() <= 1.,
        "{toasts:?}"
    );
    keys(cx, &fx, "ctrl-x");
    let shown = fx.ws.read_with(cx, |ws, _| ws.toasts());
    assert_eq!(
        shown,
        [(
            ToastKind::Clipboard { cut: true },
            "Cut: notes.txt".to_string()
        )],
        "the Cut replaced the Copy"
    );
    cx.executor().advance_clock(Duration::from_millis(3100));
    settle(cx, &fx);
    assert!(
        with_window(cx, &fx, |w, _| w.try_find("toasts").is_none()),
        "gone after 3s"
    );
}

/// `25dbea7d0`: toasts of different types shown together stack one above
/// the other, both readable, instead of overlapping.
#[gpui_kit::test]
fn simultaneous_toasts_stack_without_overlapping(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let (a, b) = fx.ws.update(cx, |ws, cx| {
        let wait = Duration::from_secs(5);
        (
            ws.show_toast_for(ToastKind::Error, "first problem".into(), wait, cx),
            ws.show_toast_for(ToastKind::Success, "second news".into(), wait, cx),
        )
    });
    settle(cx, &fx);
    let texts = all_texts(cx, &fx);
    assert!(
        texts.contains(&"first problem".to_string()) && texts.contains(&"second news".to_string()),
        "{texts:?}"
    );
    let pill = |cx: &mut TestAppContext, id: u64| {
        with_window(cx, &fx, |w, _| {
            w.try_find(("toast", id as usize)).map(|e| e.bounds())
        })
        .expect("the toast is drawn")
    };
    let (first, second) = (pill(cx, a), pill(cx, b));
    assert!(
        first.bottom() <= second.top() || second.bottom() <= first.top(),
        "stacked, not overlapping: {first:?} {second:?}"
    );
}

/// An error from a pane (here a rename that cannot happen) shows as a
/// toast in the window, not as a gpui-component notification.
#[gpui_kit::test]
fn pane_errors_show_as_toasts(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fx.ws.update(cx, |ws, cx| {
        ws.show_toast(ToastKind::Error, "Rename failed: nope".into(), cx)
    });
    settle(cx, &fx);
    assert!(all_texts(cx, &fx).contains(&"Rename failed: nope".to_string()));
    cx.executor().advance_clock(Duration::from_millis(3100));
    settle(cx, &fx);
    assert!(with_window(cx, &fx, |w, _| w.try_find("toasts").is_none()));
}

/// `CrashNotice.svelte`: the newest unseen crash report is offered once,
/// centred 40px above the bottom; Dismiss hides the banner. A second launch
/// offers nothing.
#[gpui_kit::test]
fn a_crash_report_is_offered_once_in_the_notice_banner(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let crashes = tempfile::tempdir().unwrap();
    let dir = crashes.path().to_path_buf();
    let report = explorer_gpui::model::crash::panic_report("0", "os: test", 1, "boom", "a:1:1", "");
    let written =
        explorer_platform::crash_report::publish_report(&dir, 1, report.as_bytes()).unwrap();
    let name = written.file_name().unwrap().to_str().unwrap().to_string();
    let fx = fixture_with(cx, |s| s.crash_dir = Some(dir.clone()));
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while with_window(cx, &fx, |w, _| w.try_find("crash-notice").is_none()) {
        assert!(
            std::time::Instant::now() < deadline,
            "the banner never showed"
        );
        std::thread::sleep(Duration::from_millis(10));
        settle(cx, &fx);
    }
    let banner = find_bounds(cx, &fx, "crash-notice");
    let win = window_size(cx, &fx);
    assert!(
        near(banner.center().x, win.width / 2., 1.0),
        "centred: {banner:?}"
    );
    assert!(
        near(banner.bottom(), win.height - px(40.), 0.5),
        "40px up: {banner:?}"
    );
    assert!(banner.size.width <= px(720.));
    let texts = all_texts(cx, &fx);
    assert!(
        texts
            .iter()
            .any(|t| t.starts_with("Tauri Explorer crashed last time")),
        "{texts:?}"
    );
    assert!(texts.contains(&name), "names the file: {texts:?}");
    with_window(cx, &fx, |w, cx| w.click("crash-dismiss", cx));
    settle(cx, &fx);
    assert!(with_window(cx, &fx, |w, _| w
        .try_find("crash-notice")
        .is_none()));
    assert!(
        fx.launched.lock().unwrap().is_empty(),
        "nothing opened; Report… goes to Report Issue (tests/ui_report.rs)"
    );

    let again = fixture_with(cx, |s| s.crash_dir = Some(dir.clone()));
    std::thread::sleep(Duration::from_millis(200));
    settle(cx, &again);
    assert!(
        with_window(cx, &again, |w, _| w.try_find("crash-notice").is_none()),
        "offered once"
    );
}

// ── Ghosting ──────────────────────────────────────────────────────────────

fn drawn(cx: &mut TestAppContext, fx: &Fixture, id: String) -> bool {
    with_window(cx, fx, |w, _| {
        w.try_find(SharedString::from(id))
            .is_some_and(|e| e.bounds().size.width > px(0.))
    })
}

/// Hidden entries, empty folders and cut entries draw their icon faded
/// (`ghost-<path>`) in Details, List and Tiles, and so do hidden, empty and
/// cut folders in the Miller columns; other entries draw theirs at full
/// strength (`icon-<path>`).
#[gpui_kit::test]
fn hidden_empty_and_cut_entries_are_ghosted_in_every_view(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::create_dir(fx.root.join(".cfg")).unwrap();
    fs::create_dir(fx.root.join("alpha/inner")).unwrap();
    fs::write(fx.root.join("alpha/inner/x.txt"), "x").unwrap();
    run(cx, &fx, CommandId::ToggleHidden);
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    select(cx, &fx, "no");
    keys(cx, &fx, "ctrl-x");
    let p = |name: &str| s(&fx.root.join(name));
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        run(cx, &fx, view);
        settle(cx, &fx);
        for ghosted in [".hidden", ".cfg", "beta", "notes.txt"] {
            assert!(
                drawn(cx, &fx, format!("ghost-{}", p(ghosted))),
                "{view:?}: {ghosted} ghosted"
            );
        }
        for plain in ["zeta.md", "alpha"] {
            assert!(
                drawn(cx, &fx, format!("icon-{}", p(plain))),
                "{view:?}: {plain} at full strength"
            );
        }
    }
    run(cx, &fx, CommandId::ViewDetails);
    run(cx, &fx, CommandId::MillerLayers1);
    cx.dispatch_action(fx.handle, ui::workspace::NavigateTo(p("alpha/inner")));
    for _ in 0..5 {
        cx.executor().advance_clock(Duration::from_millis(200));
        settle(cx, &fx);
    }
    // The one column lists alpha's folders: inner (on the path).
    // Go up one so the column is the root's: .cfg, alpha, beta.
    cx.dispatch_action(fx.handle, ui::workspace::NavigateTo(p("alpha")));
    for _ in 0..5 {
        cx.executor().advance_clock(Duration::from_millis(200));
        settle(cx, &fx);
    }
    for ghosted in [".cfg", "beta"] {
        assert!(
            drawn(cx, &fx, format!("ghost-{}", p(ghosted))),
            "Miller: {ghosted} ghosted"
        );
    }
    assert!(
        with_window(cx, &fx, |w, _| w
            .try_find(SharedString::from(format!("miller-entry-{}", p("alpha"))))
            .is_some()),
        "the root's column is shown"
    );
}

/// Emptiness is the app's `is_directory_empty` rule (the platform probe,
/// #2059): with hidden files off only dot-entries are invisible, so a folder
/// holding just `Thumbs.db` is not ghosted, while one holding just `.cache`
/// is.
#[gpui_kit::test]
fn only_dot_entries_make_a_folder_look_empty(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("alpha/Thumbs.db"), "x").unwrap();
    fs::write(fx.root.join("beta/.cache"), "x").unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    let p = |name: &str| s(&fx.root.join(name));
    assert!(
        drawn(cx, &fx, format!("icon-{}", p("alpha"))),
        "Thumbs.db counts"
    );
    assert!(
        drawn(cx, &fx, format!("ghost-{}", p("beta"))),
        "a dot-entry does not"
    );
}

// ── Scrollbars ────────────────────────────────────────────────────────────

/// The thin pill scrollbar (`ui::scrollbar`) lies over the right edge of
/// each scroller: the file lists in every view, the palette, Quick Open,
/// settings, the keybinding editor and the cheatsheet.
#[gpui_kit::test]
fn every_scroller_carries_the_thin_scrollbar(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let bar = |cx: &mut TestAppContext, id: &'static str| {
        with_window(cx, &fx, |w, _| w.try_find(id).map(|e| e.bounds()))
            .unwrap_or_else(|| panic!("{id} drawn"))
    };
    let pane = fx.ws.read_with(cx, |ws, cx| {
        format!("pane-{}", ws.active_pane().read(cx).id)
    });
    let list = find_bounds(cx, &fx, SharedString::from(pane));
    let details = bar(cx, "details-vbar");
    assert_eq!(details.right(), list.right(), "at the list's right edge");
    assert!(details.top() > list.top(), "below the column header");
    assert_eq!(details.bottom(), list.bottom());
    for (view, id) in [
        (CommandId::ViewList, "list-hbar"),
        (CommandId::ViewTiles, "tiles-vbar"),
    ] {
        run(cx, &fx, view);
        let b = bar(cx, id);
        assert!(
            b.size.width > px(0.) && b.size.height > px(0.),
            "{id}: {b:?}"
        );
    }
    run(cx, &fx, CommandId::ViewDetails);
    for (open, id) in [("ctrl-shift-p", "picker-vbar"), ("ctrl-p", "picker-vbar")] {
        keys(cx, &fx, open);
        let list = find_bounds(cx, &fx, "picker-list");
        assert_eq!(bar(cx, id).right(), list.right(), "{open}");
        press(cx, &fx, "escape");
    }
    for (cmd, id) in [
        (CommandId::OpenSettings, "settings-vbar"),
        (CommandId::OpenKeybindings, "kb-vbar"),
        (CommandId::ShortcutCheatsheet, "cheatsheet-vbar"),
    ] {
        run(cx, &fx, cmd);
        let b = bar(cx, id);
        assert!(b.size.height > px(0.), "{id}: {b:?}");
        press(cx, &fx, "escape");
        cx.executor().advance_clock(Duration::from_millis(400));
        settle(cx, &fx);
    }
}

/// PS-23 (`FilesSidebarView.svelte` `.sidebar-view { overflow-y: auto }`):
/// a sidebar taller than its window draws the thin bar at its right edge
/// and its rows stop short of the 8px gutter; a tall window has neither.
#[gpui_kit::test]
fn an_overflowing_sidebar_carries_the_thin_bar_in_its_gutter(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let shot = |cx: &mut TestAppContext| {
        with_window(cx, &fx, |w, cx| {
            w.render_frame(cx);
            let strip = w
                .within("sidebar-vbar")
                .try_find("scrollbar-strip")
                .map(|e| e.bounds());
            let side = w.find("sidebar").bounds();
            let row = w.find("side-Bookmarks-0").bounds();
            (strip, side, row)
        })
    };
    let (strip, side, tall) = shot(cx);
    assert_eq!(strip, None, "the sections fit");
    gpui_kit::VisualTestContext::from_window(fx.handle, cx)
        .simulate_resize(size(px(1100.), px(240.)));
    settle(cx, &fx);
    let (strip, _, short) = shot(cx);
    let strip = strip.expect("the bar's strip shows");
    assert_eq!(strip.right(), side.right(), "{strip:?} {side:?}");
    assert_eq!(strip.size.width, px(8.));
    assert!(short.right() <= strip.left(), "{short:?} {strip:?}");
    assert_eq!(
        short.right(),
        tall.right() - px(8.),
        "the gutter narrows the rows"
    );
}

/// `.commands-container { max-height: 400px }`: the palette's list, its
/// 8px padding included, never grows past 400px.
#[gpui_kit::test]
fn the_palette_list_is_capped_at_400px(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-p");
    let list = find_bounds(cx, &fx, "picker-list");
    assert_eq!(list.size.height, px(400.), "{list:?}");
}

// ── Tiles ─────────────────────────────────────────────────────────────────

/// `.name-tiles`: a long hyphenated name wraps inside its tile, at most two
/// lines (13px x 1.4), never wider than the tile; the selected tile keeps
/// its label inside too.
#[gpui_kit::test]
fn tile_labels_wrap_to_two_lines_inside_their_tile(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let long = "a-very-long-hyphenated-file-name-that-keeps-going-and-going-and-going.txt";
    fs::write(fx.root.join(long), "").unwrap();
    fs::write(fx.root.join("b".repeat(80)), "").unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    run(cx, &fx, CommandId::ViewTiles);
    select(cx, &fx, "a-v");
    for name in [long.to_string(), "b".repeat(80)] {
        let path = s(&fx.root.join(&name));
        let tile = find_bounds(cx, &fx, SharedString::from(format!("entry-{path}")));
        let label = find_bounds(cx, &fx, SharedString::from(format!("tile-name-{path}")));
        assert!(
            label.left() >= tile.left() && label.right() <= tile.right(),
            "{name}: inside its tile: {label:?} in {tile:?}"
        );
        let lines = label_lines(cx, &fx, &path);
        assert_eq!(lines.len(), 2, "{name}: two lines: {lines:?}");
        assert!(lines[1].0.ends_with('…'), "{name}: clamped: {lines:?}");
        for (text, bounds) in &lines {
            assert!(
                bounds.right() <= tile.right() && bounds.left() >= tile.left(),
                "{name}: {text:?} inside its tile: {bounds:?} in {tile:?}"
            );
        }
    }
}

/// The painted lines of one tile's name, in order, with their bounds.
fn label_lines(cx: &mut TestAppContext, fx: &Fixture, path: &str) -> Vec<(String, Bounds<Pixels>)> {
    let want = gpui_kit::ElementId::from(SharedString::from(format!("tile-name-{path}")));
    with_window(cx, fx, |w, _| {
        let mut lines: Vec<_> = gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible() && t.path().contains(&want))
            .map(|t| (t.text().to_string(), t.bounds()))
            .collect();
        lines.sort_by(|a, b| a.1.top().partial_cmp(&b.1.top()).unwrap());
        lines
    })
}

/// `.name-tiles` (`word-break: break-word`, `-webkit-line-clamp: 2`): the
/// parity harness found "Photograph|y Archive", "word_count|s.rs" and
/// "planning d…" in GPUI where the WebView keeps "Photography" whole,
/// breaks "word_counts|.rs" and ends "planning…". Metrics here are the
/// test font's, so the assertions are about where lines may break, not
/// pixel widths; the pure rules are in `domain::tile_label`'s tests.
#[gpui_kit::test]
fn tile_labels_break_where_the_webview_breaks_them(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let names = [
        "Photography Archive 2026",
        "word_counts.rs",
        "Quarterly planning documents with an exceptionally long folder name",
        "An even longer folder name that should be truncated somewhere in every view",
    ];
    for n in names {
        fs::create_dir(fx.root.join(n)).unwrap();
    }
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    run(cx, &fx, CommandId::ViewTiles);
    let text = |cx: &mut TestAppContext, n: &str| -> Vec<String> {
        label_lines(cx, &fx, &s(&fx.root.join(n)))
            .into_iter()
            .map(|(t, _)| t)
            .collect()
    };
    // The test platform's glyph widths, to tell "fits a line alone" from not.
    let width_of = |cx: &mut TestAppContext, t: &str| -> f32 {
        let t = t.to_string();
        with_window(cx, &fx, move |w, _| {
            let run = gpui_kit::TextRun {
                len: t.len(),
                font: gpui_kit::font(explorer_gpui::ui::theme::UI_FONT),
                color: gpui_kit::black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            f32::from(w.text_system().layout_line(&t, px(13.), &[run], None).width)
        })
    };
    let path = s(&fx.root.join(names[0]));
    let label = find_bounds(cx, &fx, SharedString::from(format!("tile-name-{path}")));
    let room = f32::from(label.size.width);
    // Never a break inside a word that fits a line of its own.
    for name in names {
        let lines = text(cx, name);
        assert!(lines.len() <= 2, "{name}: {lines:?}");
        for word in name.split([' ', '-']) {
            let torn = lines.iter().any(|l| {
                word.len() > 1 && l.ends_with(&word[..word.len() - 1]) && !l.ends_with(word)
            });
            let fits = width_of(cx, word) <= room;
            assert!(
                !(torn && fits),
                "{name}: {word:?} torn though it fits: {lines:?}"
            );
        }
        for l in &lines {
            assert!(
                width_of(cx, l) <= room + 0.5,
                "{name}: {l:?} wider than {room}"
            );
        }
    }
    // Leftover text ends the natural second line: whole words, then "…".
    let quarterly = text(cx, names[2]);
    assert_eq!(quarterly[0], "Quarterly", "{quarterly:?}");
    assert_eq!(quarterly[1], "planning…", "{quarterly:?}");
    let even = text(cx, names[3]);
    assert_eq!(even[0], "An even", "{even:?}");
    assert!(
        even[1].starts_with("longer") && even[1].ends_with('…'),
        "{even:?}"
    );
    // A name that is one long word breaks where it overflows.
    let counts = text(cx, names[1]);
    assert_eq!(counts.concat(), "word_counts.rs", "{counts:?}");
}

/// `MaterialFileIcon.svelte`: in Tiles, a file with no artwork of its own
/// draws the label sheet with its extension ("BIN"); in Details it keeps
/// the plain document icon. The parity report found GPUI's `archive.bin`
/// tile with a plain icon.
#[gpui_kit::test]
fn an_unknown_files_tile_shows_its_extension_label(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("archive.bin"), [0u8, 1, 2]).unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    let entry = SharedString::from(format!("entry-{}", s(&fx.root.join("archive.bin"))));
    let texts_of = |cx: &mut TestAppContext| {
        let want = gpui_kit::ElementId::from(entry.clone());
        with_window(cx, &fx, |w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| t.visible() && t.path().contains(&want))
                .map(|t| t.text().to_string())
                .collect::<Vec<_>>()
        })
    };
    assert!(
        !texts_of(cx).contains(&"BIN".to_string()),
        "Details: no label"
    );
    run(cx, &fx, CommandId::ViewTiles);
    let texts = texts_of(cx);
    assert!(texts.contains(&"BIN".to_string()), "{texts:?}");
}

/// `.tile-item { padding: 6px 4px 6px; border: 1px solid transparent }`
/// (small tiles): the name wraps within the tile less 5px a side, so
/// neighbouring names keep 10px or more between them. The parity report
/// found GPUI's names spanning the whole track, `photo-02.jpg
/// photo-03.png` about 3px apart, where the WebView wraps them.
#[gpui_kit::test]
fn tile_names_keep_the_tiles_side_padding(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewTiles);
    let mut checked = 0;
    for entry in fs::read_dir(&fx.root).unwrap() {
        let path = s(&entry.unwrap().path());
        let tile = SharedString::from(format!("entry-{path}"));
        let name = SharedString::from(format!("tile-name-{path}"));
        let (Some(tile), Some(label)) = (
            with_window(cx, &fx, |w, _| w.try_find(tile).map(|e| e.bounds())),
            with_window(cx, &fx, |w, _| w.try_find(name).map(|e| e.bounds())),
        ) else {
            continue;
        };
        checked += 1;
        assert!(
            (label.left() - tile.left() - px(5.)).abs() < px(0.5)
                && (tile.right() - label.right() - px(5.)).abs() < px(0.5),
            "{path}: the name is inset 5px a side: {label:?} in {tile:?}"
        );
    }
    assert!(checked > 0, "tiles drawn");
}

/// `NavigationBar.svelte`: a 40px bar with 28px buttons, and the root
/// anchor drawn as the WebView's 14px folder (a home outline under `~`).
#[gpui_kit::test]
fn the_navigation_bar_is_40px_with_28px_buttons_and_a_14px_anchor(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let nav = find_bounds(cx, &fx, "nav-bar");
    assert_eq!(nav.size.height, px(40.), "{nav:?}");
    for id in ["back", "forward", "up"] {
        let b = find_bounds(cx, &fx, id);
        assert_eq!(b.size, size(px(28.), px(28.)), "{id}");
        assert!(
            near(b.center().y, nav.center().y, 1.0),
            "{id} centred: {b:?}"
        );
    }
    let anchor = find_bounds(cx, &fx, "crumb-anchor");
    // 14px glyph inside 3px/4px padding.
    assert!(near(anchor.size.width, px(14. + 8.), 0.5), "{anchor:?}");
}

/// `.search-container`: 16px padding around the 16px input (CSS `normal`
/// line height, ~19.4px for Inter) and a divider: the palette's row is held
/// open by its 18px ">" at the body's 1.5 line height (60px), Quick Open's
/// by the input (~52px).
#[gpui_kit::test]
fn picker_input_rows_match_the_webview_heights(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-p");
    let palette = find_bounds(cx, &fx, "picker-input-row");
    press(cx, &fx, "escape");
    keys(cx, &fx, "ctrl-p");
    let quick = find_bounds(cx, &fx, "picker-input-row");
    assert!(
        near(palette.size.height, px(60.), 1.0),
        "palette {palette:?}"
    );
    assert!(
        near(quick.size.height, px(52.4), 1.0),
        "Quick Open {quick:?}"
    );
}

/// `QuickOpen.svelte`: the selected row's icon turns white on the accent
/// fill; other rows keep their colours.
#[gpui_kit::test]
fn quick_open_whitens_the_selected_rows_icon(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.executor().allow_parking();
    fs::write(fx.root.join("needle-a.txt"), "").unwrap();
    fs::write(fx.root.join("needle-b.txt"), "").unwrap();
    keys(cx, &fx, "ctrl-p");
    type_text(cx, &fx, "needle");
    cx.executor().advance_clock(Duration::from_millis(200));
    wait_for(cx, &fx, "the walk", |cx, fx| {
        quick_open_labels(cx, fx).len() >= 2
    });
    let white = |cx: &mut TestAppContext, i: usize| {
        with_window(cx, &fx, |w, _| {
            w.try_find(("quick-open-icon-white", i)).is_some()
        })
    };
    assert!(white(cx, 0), "the selected row's icon is white");
    assert!(!white(cx, 1), "the others keep their colours");
    press(cx, &fx, "down");
    assert!(white(cx, 1) && !white(cx, 0), "it follows the selection");
}

/// PIX-2(u) (`QuickOpen.svelte`: `class:file-icon={result.kind !==
/// "directory"}`): only a file's icon turns white when selected; a selected
/// folder keeps its folder colour (quick-open-empty's recent folder).
#[gpui_kit::test]
fn a_selected_folders_icon_keeps_its_colour(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.executor().allow_parking();
    fs::create_dir(fx.root.join("needle-dir")).unwrap();
    fs::write(fx.root.join("needle-file.txt"), "").unwrap();
    keys(cx, &fx, "ctrl-p");
    type_text(cx, &fx, "needle");
    cx.executor().advance_clock(Duration::from_millis(200));
    wait_for(cx, &fx, "the walk", |cx, fx| {
        quick_open_labels(cx, fx).len() >= 2
    });
    let labels = quick_open_labels(cx, &fx);
    let dir = labels
        .iter()
        .position(|l| l.contains("needle-dir"))
        .unwrap_or_else(|| panic!("the folder listed: {labels:?}"));
    for _ in 0..dir {
        press(cx, &fx, "down");
    }
    let white = |cx: &mut TestAppContext, i: usize| {
        with_window(cx, &fx, |w, _| {
            w.try_find(("quick-open-icon-white", i)).is_some()
        })
    };
    assert!(!white(cx, dir), "the selected folder keeps its colour");
    press(cx, &fx, if dir == 0 { "down" } else { "up" });
    let file = if dir == 0 { 1 } else { dir - 1 };
    assert!(white(cx, file), "a selected file's icon is white");
}

/// `StatusBar.svelte`'s path is `direction: rtl; text-align: right`: flush
/// right inside the 16px inset, with the leading "/" drawn at the end.
#[gpui_kit::test]
fn the_status_path_reads_right_to_left(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // A POSIX path's leading "/" moves to the right end; a drive path starts
    // with a letter, which the bidi algorithm leaves in place.
    let want = if cfg!(windows) {
        s(&fx.root)
    } else {
        format!("{}/", s(&fx.root).trim_start_matches('/'))
    };
    let bar = find_bounds(cx, &fx, "status-bar");
    let text = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|t| t.visible() && t.text() == want.as_str())
            .map(|t| t.bounds())
    })
    .unwrap_or_else(|| panic!("{want} shown"));
    assert!(
        near(text.right(), bar.right() - px(16.), 1.0),
        "flush right: {text:?}"
    );
}

/// `.settings-search`: 200px wide, 5px/10px padding around a 13px input
/// at CSS `normal` line height, inside a 1px border (about 27.75px), not
/// gpui-component's taller ringed field.
#[gpui_kit::test]
fn the_settings_filter_field_has_the_webview_box(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::OpenSettings);
    let field = find_bounds(cx, &fx, "settings-filter");
    assert!(near(field.size.width, px(200.), 0.5), "{field:?}");
    assert!(near(field.size.height, px(27.75), 0.5), "{field:?}");
}

/// `docs/lessons/678`: an empty folder's ghost clears when this app moves
/// something into it, even though the pane showing it lists another folder
/// whose own contents did not change.
#[gpui_kit::test]
fn a_folder_stops_looking_empty_once_the_app_copies_into_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = s(&fx.root.join("alpha"));
    keys(cx, &fx, "ctrl-shift-d");
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    keys(cx, &fx, "alt-right");
    assert_eq!(path(cx, &fx), s(&fx.root), "the first pane shows the root");
    assert!(
        drawn(cx, &fx, format!("ghost-{alpha}")),
        "alpha starts empty and ghosted"
    );
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-shift-f5");
    assert!(fx.root.join("alpha/notes.txt").is_file());
    settle(cx, &fx);
    assert!(
        drawn(cx, &fx, format!("icon-{alpha}")),
        "alpha is no longer ghosted in the root's pane"
    );
}

/// A list that fits reserves no scrollbar gutter: the rows run to the edge.
#[gpui_kit::test]
fn a_list_that_fits_reserves_no_gutter(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let bar = find_bounds(cx, &fx, "details-vbar");
    let viewport = find_bounds(cx, &fx, "details-scroll");
    assert_eq!(viewport.right(), bar.right(), "{viewport:?} / {bar:?}");
}

/// Open in Terminal (`ContextMenu.svelte` → `openTerminal`): the background
/// menu opens the user's terminal at the folder with the configured
/// `terminalApp`, through the terminal seam (nothing starts in tests); a
/// failure is a toast. Without the integrated terminal, Open Terminal Here
/// does the same (#237).
type TerminalLog = Rc<std::cell::RefCell<Vec<(String, Option<String>)>>>;

#[gpui_kit::test]
fn open_in_terminal_starts_the_users_terminal_at_the_folder(cx: &mut TestAppContext) {
    let asked: TerminalLog = Rc::default();
    let log = asked.clone();
    let fx = fixture_with(cx, move |state| {
        state.settings.terminal_app = "kitty".into();
        state.terminal = Rc::new(move |path: String, terminal: Option<String>| {
            log.borrow_mut().push((path, terminal.clone()));
            Box::pin(async move {
                match terminal.as_deref() {
                    Some("broken") => Err("No terminal emulator found".to_string()),
                    _ => Ok(()),
                }
            })
        });
    });
    with_window(cx, &fx, |w, cx| w.right_click("details-rows-port", cx));
    settle(cx, &fx);
    let labels: Vec<String> = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().iter().any(|p| p.to_string() == "popup-menu"))
            .map(|t| t.text().to_string())
            .collect()
    });
    assert!(
        labels.contains(&"Open in Terminal".to_string()),
        "{labels:?}"
    );
    // Paste, ─, New folder, New file, Open in Terminal.
    let ix = 4;
    with_window(cx, &fx, |w, cx| w.within("popup-menu").click(ix, cx));
    settle(cx, &fx);
    assert_eq!(
        asked.borrow().as_slice(),
        [(s(&fx.root), Some("kitty".to_string()))]
    );
    cx.update(|cx| {
        AppState::update_settings(cx, |s| {
            s.enable_terminal = false;
            s.terminal_app = "broken".into();
        })
    });
    settle(cx, &fx);
    run(cx, &fx, CommandId::OpenTerminal);
    assert_eq!(asked.borrow().len(), 2);
    assert!(toasts(cx, &fx).contains(&(
        ToastKind::Error,
        "Open terminal failed: No terminal emulator found".into()
    )));
}

fn picker_selected(cx: &mut TestAppContext, fx: &Fixture) -> usize {
    fx.ws
        .read_with(cx, |ws, cx| ws.picker().map(|p| p.read(cx).selected))
        .expect("the picker")
}

/// LB:palette-page-keys (`palette-page-keys.spec.ts`, #1419): PageDown and
/// PageUp move the highlight ten rows in the command palette and stop at
/// the ends (the arrows wrap; pages do not).
#[gpui_kit::test]
fn palette_page_keys_move_ten_rows_and_clamp(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-shift-p");
    let count = fx.ws.read_with(cx, |ws, cx| {
        ws.picker().map(|p| p.read(cx).item_labels().len()).unwrap()
    });
    assert!(count > 20, "{count}");
    assert_eq!(picker_selected(cx, &fx), 0);
    press(cx, &fx, "pagedown");
    assert_eq!(picker_selected(cx, &fx), 10);
    press(cx, &fx, "pageup");
    assert_eq!(picker_selected(cx, &fx), 0);
    press(cx, &fx, "pageup");
    assert_eq!(picker_selected(cx, &fx), 0, "no wrap at the top");
    for _ in 0..count / 10 + 1 {
        press(cx, &fx, "pagedown");
    }
    assert_eq!(picker_selected(cx, &fx), count - 1);
    press(cx, &fx, "pagedown");
    assert_eq!(picker_selected(cx, &fx), count - 1, "no wrap at the bottom");
}

/// LB:quick-open-large-directory, LB:palette-page-keys
/// (`quick-open-large-directory.spec.ts`, #651; `palette-page-keys.spec.ts`
/// "quick open"): a broad query in a folder of 5,000 files lists matches
/// within a second of the debounce, capped at 20 rows, and the page keys
/// move ten and clamp at row 19.
#[gpui_kit::test]
fn quick_open_in_a_huge_folder_is_bounded_and_pages_by_ten(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.executor().allow_parking();
    let huge = fx.root.join("huge");
    fs::create_dir(&huge).unwrap();
    for i in 0..5000 {
        fs::write(huge.join(format!("file-{i:05}.txt")), "").unwrap();
    }
    keys(cx, &fx, "ctrl-l");
    type_text(cx, &fx, &s(&huge));
    press(cx, &fx, "enter");
    keys(cx, &fx, "ctrl-p");
    type_text(cx, &fx, "file");
    cx.executor().advance_clock(Duration::from_millis(200));
    let started = std::time::Instant::now();
    wait_for(cx, &fx, "the walk", |cx, fx| {
        quick_open_labels(cx, fx).len() == 20
    });
    // The spec's 1s is the mock backend's budget in a browser. Here a real
    // 5,000-file walk runs off the UI thread while a parallel suite loads
    // the machine, so the bound is generous: it catches a walk that blocks
    // or rescans per keystroke (seconds), not scheduler noise.
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert!(quick_open_labels(cx, &fx)[0].contains("file"));
    // Later snapshots may re-rank the rows while paging: the highlight keeps
    // its index, so the paging below holds mid-walk too.
    assert_eq!(picker_selected(cx, &fx), 0);
    press(cx, &fx, "pagedown");
    assert_eq!(picker_selected(cx, &fx), 10);
    press(cx, &fx, "pagedown");
    assert_eq!(picker_selected(cx, &fx), 19);
    press(cx, &fx, "pagedown");
    assert_eq!(picker_selected(cx, &fx), 19);
    press(cx, &fx, "pageup");
    assert_eq!(picker_selected(cx, &fx), 9);
    press(cx, &fx, "pageup");
    press(cx, &fx, "pageup");
    assert_eq!(picker_selected(cx, &fx), 0);
}

fn requery_picker(cx: &mut TestAppContext, fx: &Fixture) {
    let picker = fx
        .ws
        .read_with(cx, |ws, _| ws.picker())
        .expect("the picker");
    picker.update(cx, |p, cx| p.requery(cx));
    settle(cx, fx);
}

/// Quick Open keeps the highlighted row index across a re-rank, clamped to
/// the rows (`quick-open-session.svelte.ts` `clampSelection` in
/// `publishBackend` and `rerank`): a paged highlight never jumps back to the
/// top, and it does not chase its old path either.
#[gpui_kit::test]
fn quick_open_keeps_the_highlighted_index_across_a_rerank(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.executor().allow_parking();
    let dir = fx.root.join("many");
    fs::create_dir(&dir).unwrap();
    for i in 0..30 {
        fs::write(dir.join(format!("item-{i:02}.txt")), "").unwrap();
    }
    keys(cx, &fx, "ctrl-l");
    type_text(cx, &fx, &s(&dir));
    press(cx, &fx, "enter");
    keys(cx, &fx, "ctrl-p");
    type_text(cx, &fx, "item");
    cx.executor().advance_clock(Duration::from_millis(200));
    wait_for(cx, &fx, "the walk", |cx, fx| {
        fx.ws
            .read_with(cx, |ws, cx| ws.picker().map(|p| !p.read(cx).searching))
            .unwrap_or(false)
    });
    press(cx, &fx, "pagedown");
    assert_eq!(picker_selected(cx, &fx), 10);
    let before = quick_open_labels(cx, &fx);
    // A row below the highlight gains frecency and re-ranks above it.
    let climber = s(&dir.join(&before[15]));
    let now = AppState::now_ms();
    cx.update(|cx| {
        AppState::update_store(cx, |st| {
            for t in 0..5 {
                st.record_access(&climber, now - t * 1000);
            }
        })
    });
    requery_picker(cx, &fx);
    let after = quick_open_labels(cx, &fx);
    assert_ne!(after, before, "the rows re-ranked");
    assert_eq!(picker_selected(cx, &fx), 10, "{after:?}");

    // The Recent list shrinks under a highlight past its end: it clamps.
    press(cx, &fx, "escape");
    // The Recent list shows ten rows, as the WebView's `slice(0, 10)`.
    let recents: Vec<String> = (0..10)
        .map(|i| s(&dir.join(format!("item-{i:02}.txt"))))
        .collect();
    cx.update(|cx| {
        AppState::update_store(cx, |st| {
            for r in &recents {
                st.add_recent(r, false);
            }
        })
    });
    keys(cx, &fx, "ctrl-p");
    assert_eq!(quick_open_labels(cx, &fx).len(), 10);
    press(cx, &fx, "pagedown");
    assert_eq!(picker_selected(cx, &fx), 9);
    cx.update(|cx| {
        AppState::update_store(cx, |st| {
            for r in &recents[..6] {
                st.remove_recent(r);
            }
        })
    });
    requery_picker(cx, &fx);
    let left = quick_open_labels(cx, &fx).len();
    assert!(left < 9, "the list shrank past the highlight: {left}");
    assert_eq!(picker_selected(cx, &fx), left - 1);
}

fn nav_tip(cx: &mut TestAppContext, id: CommandId) -> String {
    cx.read(|cx| explorer_gpui::ui::workspace::nav_tooltip(cx, id))
}

/// LB:navigation-shortcut-tooltips (`navigation-shortcut-tooltips.spec.ts`):
/// the Back and Forward tooltips name the default bindings with the
/// WebView's arrow glyphs, follow a rebinding (whose keys then navigate),
/// and name no shortcut once the commands are unbound.
#[gpui_kit::test]
fn nav_tooltips_name_the_effective_shortcut(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    assert_eq!(
        nav_tip(cx, CommandId::GoBack),
        "Back (Ctrl+Alt+\u{2190}) \u{2014} right-click for history"
    );
    assert_eq!(
        nav_tip(cx, CommandId::GoForward),
        "Forward (Ctrl+Alt+\u{2192}) \u{2014} right-click for history"
    );

    let set = |cx: &mut TestAppContext, pairs: &[(&str, Option<&str>)]| {
        let overrides = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.map(str::to_string)))
            .collect();
        cx.update(|cx| AppState::set_keybindings(cx, overrides));
        settle(cx, &fx);
    };
    set(
        cx,
        &[
            ("navigation.goBack", Some("Ctrl+Shift+B")),
            ("navigation.goForward", Some("Ctrl+Shift+J")),
        ],
    );
    assert_eq!(
        nav_tip(cx, CommandId::GoBack),
        "Back (Ctrl+Shift+B) \u{2014} right-click for history"
    );
    assert_eq!(
        nav_tip(cx, CommandId::GoForward),
        "Forward (Ctrl+Shift+J) \u{2014} right-click for history"
    );
    let start = path(cx, &fx);
    keys(cx, &fx, "ctrl-l");
    type_text(cx, &fx, &s(&fx.root.join("alpha")));
    press(cx, &fx, "enter");
    assert_eq!(path(cx, &fx), s(&fx.root.join("alpha")));
    keys(cx, &fx, "ctrl-shift-b");
    assert_eq!(path(cx, &fx), start, "the rebound Back");
    keys(cx, &fx, "ctrl-shift-j");
    assert_eq!(
        path(cx, &fx),
        s(&fx.root.join("alpha")),
        "the rebound Forward"
    );

    set(
        cx,
        &[("navigation.goBack", None), ("navigation.goForward", None)],
    );
    assert_eq!(
        nav_tip(cx, CommandId::GoBack),
        "Back \u{2014} right-click for history"
    );
    assert_eq!(
        nav_tip(cx, CommandId::GoForward),
        "Forward \u{2014} right-click for history"
    );
}

/// LN:smoke (`e2e-tauri/specs/smoke.spec.ts`): a fresh window shows its
/// title bar, and Ctrl+Shift+P opens the command palette.
#[gpui_kit::test]
fn a_fresh_window_shows_its_title_bar_and_ctrl_shift_p_opens_the_palette(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let bar = with_window(cx, &fx, |w, _| w.try_find("title-bar").map(|e| e.bounds()));
    // macOS keeps its native title bar: the app draws no row of its own
    // without the integrated setting.
    if !cfg!(target_os = "macos") {
        let bar = bar.expect("the title bar");
        assert!(bar.size.width > px(0.) && bar.size.height > px(0.));
        assert_eq!(bar.top(), px(0.));
    }
    keys(cx, &fx, "ctrl-shift-p");
    let kind = fx
        .ws
        .read_with(cx, |ws, cx| ws.picker().map(|p| p.read(cx).kind));
    assert_eq!(kind, Some(explorer_gpui::ui::picker::PickerKind::Commands));
}

/// LB:recent-count-menu (`recent-count-menu.spec.ts` "Recent header menu
/// opens at the pointer at 120% / 80% zoom", #1945): the menu's corner is
/// where the right button was pressed, or clamped inside the window.
#[gpui_kit::test]
fn the_recent_header_menu_opens_at_the_pointer_at_any_zoom(cx: &mut TestAppContext) {
    use gpui_kit::test::ClickOptions;
    let fx = fixture(cx);
    let d = fx.root.join("recent-dir");
    fs::create_dir(&d).unwrap();
    let now = AppState::now_ms();
    cx.update(|cx| AppState::update_store(cx, |st| st.record_access(&s(&d), now - 60_000)));
    settle(cx, &fx);
    for zoom in [120u32, 80] {
        cx.update(|cx| AppState::update_settings(cx, |st| st.zoom_level = zoom as f64));
        settle(cx, &fx);
        let header = with_window(cx, &fx, |w, _| w.find("side-header-Recent").bounds());
        let offset = gpui_kit::point(header.size.width * 0.75, header.size.height / 2.);
        let pointer = header.origin + offset;
        with_window(cx, &fx, |w, cx| {
            w.click_with_options(
                "side-header-Recent",
                ClickOptions::new()
                    .with_offset(offset)
                    .with_button(gpui_kit::MouseButton::Right),
                cx,
            )
        });
        settle(cx, &fx);
        let menu = with_window(cx, &fx, |w, _| w.find("popup-menu").bounds());
        let viewport = with_window(cx, &fx, |w, _| w.viewport_size());
        let clamped_y = pointer.y.min(viewport.height - menu.size.height - px(8.));
        assert!(
            (menu.origin.x - pointer.x).abs() <= px(2.)
                && (menu.origin.y - clamped_y).abs() <= px(2.),
            "zoom {zoom}: menu at {:?}, pointer {pointer:?}",
            menu.origin
        );
        press(cx, &fx, "escape");
        assert!(with_window(cx, &fx, |w, _| w
            .try_find("popup-menu")
            .is_none()));
    }
}

/// LB:recent-location-downvote (`recent-location-downvote.spec.ts`, #754),
/// in every view: dismissing a Recent folder lowers its score and hides
/// it; browsing into it neither restores it nor changes any score; a file
/// previewed there brings it back with a higher score, leaving the other
/// folder's alone.
#[gpui_kit::test]
fn a_dismissed_recent_folder_stays_hidden_while_browsed_and_returns_after_a_preview(
    cx: &mut TestAppContext,
) {
    for (n, view) in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ]
    .into_iter()
    .enumerate()
    {
        let fx = fixture(cx);
        let target = fx.root.join(format!("project{n}"));
        let other = target.join("src");
        fs::create_dir_all(&other).unwrap();
        fs::write(target.join("README.md"), "# readme").unwrap();
        let (t, o) = (s(&target), s(&other));
        let now = AppState::now_ms();
        cx.update(|cx| {
            AppState::update_store(cx, |st| {
                for age in [3, 2, 1, 0] {
                    st.record_access(&t, now - age * 3_600_000);
                }
                st.record_access(&o, now - 4 * 3_600_000);
                st.record_access(&o, now - 4 * 3_600_000);
            })
        });
        run(cx, &fx, view);
        let name = format!("project{n}");
        let scores = |cx: &mut TestAppContext| {
            cx.read(|cx| {
                let st = &AppState::get(cx).store;
                (st.frecency_of(&t, now), st.frecency_of(&o, now))
            })
        };
        assert!(sidebar_recent(cx).contains(&name), "{view:?}");
        assert!(sidebar_recent(cx).contains(&"src".to_string()));
        let before = scores(cx);

        // The row's "Remove from Recent" (the WebView's hover button).
        let row = sidebar_recent(cx).iter().position(|l| *l == name).unwrap();
        let id = format!("side-Recent-{row}");
        assert_eq!(texts_in(cx, &fx, &id).first(), Some(&name));
        with_window(cx, &fx, |w, cx| w.right_click(SharedString::from(id), cx));
        settle(cx, &fx);
        with_window(cx, &fx, |w, cx| w.within("popup-menu").click(0usize, cx));
        settle(cx, &fx);
        assert!(!sidebar_recent(cx).contains(&name), "{view:?}: dismissed");
        let reduced = scores(cx);
        assert!(
            reduced.0 > 0. && reduced.0 < before.0,
            "{view:?}: {before:?} -> {reduced:?}"
        );
        assert_eq!(reduced.1, before.1);

        keys(cx, &fx, "ctrl-l");
        type_text(cx, &fx, &t);
        press(cx, &fx, "enter");
        assert_eq!(path(cx, &fx), t);
        assert!(
            !sidebar_recent(cx).contains(&name),
            "{view:?}: browsing keeps it hidden"
        );
        assert_eq!(scores(cx), reduced, "{view:?}: browsing records nothing");

        select(cx, &fx, "read");
        // Past the type-ahead, so Space previews instead of extending it.
        cx.executor().advance_clock(Duration::from_secs(1));
        keys(cx, &fx, "space");
        assert!(
            with_window(cx, &fx, |w, _| w.try_find("preview-pane").is_some()),
            "{view:?}: the preview opened"
        );
        assert!(
            sidebar_recent(cx).contains(&name),
            "{view:?}: back after a preview"
        );
        let recovered = scores(cx);
        assert!(recovered.0 > reduced.0, "{view:?}");
        assert_eq!(recovered.1, reduced.1);
    }
}

/// C:7c747ee83 (#438, `quickopen-downvote.spec.ts`): clicking a row's
/// downvote button keeps the keyboard in Quick Open: the arrows still
/// move the highlight, typing still filters, Ctrl+Delete still downvotes
/// and Escape still closes.
#[gpui_kit::test]
fn the_downvote_button_leaves_the_keyboard_in_quick_open(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let paths: Vec<String> = ["notes.txt", "zeta.md", "alpha", "beta"]
        .iter()
        .map(|n| s(&fx.root.join(n)))
        .collect();
    cx.update(|cx| {
        AppState::update_store(cx, |st| {
            for p in &paths {
                st.add_recent(p, !p.ends_with(".txt") && !p.ends_with(".md"));
            }
        })
    });
    keys(cx, &fx, "ctrl-p");
    let before = quick_open_labels(cx, &fx).len();
    with_window(cx, &fx, |w, cx| w.hover(("picker-item", 0usize), cx));
    settle(cx, &fx);
    with_window(cx, &fx, |w, cx| {
        w.click(("quick-open-downvote", 0usize), cx)
    });
    settle(cx, &fx);
    assert_eq!(quick_open_labels(cx, &fx).len(), before - 1);
    assert_eq!(picker_selected(cx, &fx), 0);
    press(cx, &fx, "down");
    assert_eq!(picker_selected(cx, &fx), 1, "the arrows still move");
    keys(cx, &fx, "ctrl-delete");
    assert_eq!(
        quick_open_labels(cx, &fx).len(),
        before - 2,
        "Ctrl+Delete still works"
    );
    type_text(cx, &fx, "zeta");
    assert_eq!(
        quick_open_labels(cx, &fx).first().map(String::as_str),
        Some("zeta.md")
    );
    press(cx, &fx, "escape");
    assert!(
        fx.ws.read_with(cx, |ws, _| ws.picker().is_none()),
        "Escape closes"
    );
}

/// `OVERLAY_IDS`: Quick Open, the command palette and the theme picker are
/// modal like the dialogs, so a window command (Ctrl+T) pressed in one
/// opens no tab behind it; each still works once it closes.
#[gpui_kit::test]
fn pickers_own_the_keyboard_like_dialogs(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let tabs = tab_count(cx, &fx);
    for open in ["ctrl-p", "ctrl-shift-p", "theme"] {
        if open == "theme" {
            run(cx, &fx, CommandId::SwitchTheme);
            assert!(fx.ws.read_with(cx, |ws, _| ws.theme_picker().is_some()));
        } else {
            keys(cx, &fx, open);
            assert!(fx.ws.read_with(cx, |ws, _| ws.picker().is_some()), "{open}");
        }
        keys(cx, &fx, "ctrl-t");
        assert_eq!(tab_count(cx, &fx), tabs, "no tab behind {open}");
        keys(cx, &fx, "escape");
        assert!(fx.ws.read_with(cx, |ws, _| ws.picker().is_none()
            && ws.theme_picker().is_none()));
    }
    keys(cx, &fx, "ctrl-t");
    assert_eq!(tab_count(cx, &fx), tabs + 1);
}

/// #1960 (`rename-per-pane.spec.ts` "shortcuts with the box focused"): the
/// focused rename box is an exclusive field, so window shortcuts (Ctrl+T,
/// Ctrl+W) reach the field, not the window, and the typed name still
/// commits.
#[gpui_kit::test]
fn window_shortcuts_in_the_rename_box_stay_with_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    let tabs = tab_count(cx, &fx);
    keys(cx, &fx, "f2");
    keys(cx, &fx, "ctrl-t");
    keys(cx, &fx, "ctrl-w");
    assert_eq!(tab_count(cx, &fx), tabs, "no tab opened or closed");
    type_text(cx, &fx, "renamed");
    press(cx, &fx, "enter");
    assert!(fx.root.join("renamed.txt").exists(), "the rename went on");
    assert!(!fx.root.join("notes.txt").exists());
    keys(cx, &fx, "ctrl-t");
    assert_eq!(
        tab_count(cx, &fx),
        tabs + 1,
        "the list's Ctrl+T still works"
    );
}

/// "a rename with no focused editor blocks nothing" (`rename-per-pane.spec`,
/// DV-RPP-1): a hidden tab opens a rename that no focused box shows (the
/// spec's `startRename` on that tab's store); Ctrl+T and the palette still
/// work in the shown tab.
#[gpui_kit::test]
fn a_rename_with_no_focused_editor_blocks_nothing(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let first = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let tabs = tab_count(cx, &fx);
    keys(cx, &fx, "ctrl-t");
    assert_eq!(tab_count(cx, &fx), tabs + 1);
    let path = first.read_with(cx, |p, _| p.state.path_at(0));
    with_window(cx, &fx, |w, cx| {
        first.update(cx, |p, cx| p.start_unfocused_rename(&path, w, cx))
    });
    settle(cx, &fx);
    assert!(
        first.read_with(cx, |p, _| p.state.edit.is_some()),
        "the hidden tab's rename is open"
    );

    keys(cx, &fx, "ctrl-t");
    assert_eq!(tab_count(cx, &fx), tabs + 2, "Ctrl+T opens a tab");
    keys(cx, &fx, "ctrl-shift-p");
    assert!(
        with_window(cx, &fx, |w, _| w.try_find("picker").is_some()),
        "the palette opens"
    );
    keys(cx, &fx, "escape");

    // The shown tab's own unfocused rename blocks nothing either: only a
    // focused box keeps the window's keys (#1960).
    let shown = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let path = shown.read_with(cx, |p, _| p.state.path_at(0));
    with_window(cx, &fx, |w, cx| {
        shown.update(cx, |p, cx| p.start_unfocused_rename(&path, w, cx))
    });
    settle(cx, &fx);
    assert!(shown.read_with(cx, |p, _| p.state.edit.is_some()));
    keys(cx, &fx, "ctrl-t");
    assert_eq!(tab_count(cx, &fx), tabs + 3, "Ctrl+T opens a tab");
}

/// Review C: a command the rename box keeps for itself is not run, so it is
/// not recorded in the recent-actions trail either (the WebView records
/// nothing for keys its exclusive field passes).
#[gpui_kit::test]
fn a_command_kept_by_the_rename_box_is_not_recorded(cx: &mut TestAppContext) {
    use explorer_gpui::domain::commands::CommandId;
    let key = "view.toggleStatusBar";
    let fx = fixture(cx);
    select(cx, &fx, "n");
    keys(cx, &fx, "f2");
    let shown = cx.read(|cx| AppState::get(cx).settings.show_status_bar);
    cx.dispatch_action(fx.handle, Run::keys(CommandId::ToggleStatusBar));
    settle(cx, &fx);
    assert_eq!(
        cx.read(|cx| AppState::get(cx).settings.show_status_bar),
        shown,
        "the rename box kept it"
    );
    assert!(
        !explorer_platform::recent_actions::render().contains(key),
        "not run, so not in the trail"
    );
    press(cx, &fx, "escape");
    cx.dispatch_action(fx.handle, Run::keys(CommandId::ToggleStatusBar));
    settle(cx, &fx);
    assert!(explorer_platform::recent_actions::render().contains(key));
}

fn found(
    cx: &mut TestAppContext,
    fx: &Fixture,
    id: &str,
) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
    let id = id.to_string();
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

/// DV-P4, `FileList.svelte`'s `.empty-state`: a 48px folder glyph, "This
/// folder is empty" 12px below it, and the Go back pill 12px + 8px below
/// that, centred under each other; Go back returns to the folder the user
/// came from, not the parent (C:f08a28e79).
#[gpui_kit::test]
fn an_empty_folder_shows_the_webviews_empty_state_and_go_back_returns(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let empty = fx.root.join("beta").join("void");
    fs::create_dir(&empty).unwrap();
    let typed = s(&empty);
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |p, cx| p.navigate(&typed, cx))
    });
    settle(cx, &fx);
    let glyph = found(cx, &fx, "empty-state-glyph").expect("glyph");
    let button = found(cx, &fx, "go-back").expect("Go back");
    assert!(
        (f32::from(glyph.size.width) - 48.).abs() < 0.5
            && (f32::from(glyph.size.height) - 48.).abs() < 0.5,
        "{glyph:?}"
    );
    let centre = |b: gpui_kit::Bounds<gpui_kit::Pixels>| f32::from(b.center().x);
    assert!((centre(glyph) - centre(button)).abs() < 1.0);
    // 12px gap, the 14px text's line (about 1.5em), 12px gap, then the
    // pill's 8px margin.
    let between = f32::from(button.top()) - f32::from(glyph.bottom());
    assert!(
        (32. + 14.0..=32. + 24.).contains(&between),
        "text and gaps between the glyph and the pill: {between}"
    );
    // 6px padding above and below 13px text, a 1px border each side.
    let height = f32::from(button.size.height);
    assert!((20.0..=34.0).contains(&height), "pill height {height}");
    assert!(
        f32::from(button.size.width) > 80.,
        "chevron + label + 14px padding"
    );
    cx.update_window(fx.handle, |_, w, cx| w.click("go-back", cx))
        .unwrap();
    settle(cx, &fx);
    assert_eq!(path(cx, &fx), s(&fx.root), "back, not up to beta");
}

/// DV-P4: `.go-up-button:hover` fills the pill with `--subtle-fill-secondary`
/// (the theme's hover fill), not the control's own secondary fill.
#[gpui_kit::test]
fn the_empty_states_go_back_pill_takes_the_hover_fill(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let empty = fx.root.join("beta").join("void");
    fs::create_dir(&empty).unwrap();
    let typed = s(&empty);
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |p, cx| p.navigate(&typed, cx))
    });
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| w.hover("go-back", cx))
        .unwrap();
    settle(cx, &fx);
    let button = found(cx, &fx, "go-back").expect("Go back");
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    // Inside the pill, clear of its border and its chevron.
    let probe = gpui_kit::point(
        f32::from(button.right()) - 4.,
        f32::from(button.top()) + f32::from(button.size.height) / 2.,
    );
    let tk = cx.read(explorer_gpui::ui::theme::Tokens::get);
    match common::paint::top_paint(&quads, scale, probe) {
        Some(common::paint::Paint::Solid(c)) => assert!(
            common::paint::same(c, tk.c(|t| t.hover)),
            "{c:?} is the hover fill {:?}",
            tk.c(|t| t.hover)
        ),
        other => panic!("not a solid fill: {other:?}"),
    }
}

// ── Auto-enter single subfolder ────────────────────────────────────────────

/// root/chain/{a/, .dot}, chain/a/{b/, ghost.txt (manually hidden)},
/// chain/a/b/{x.txt, y.txt}: with Auto-Enter Single Subfolder on.
fn auto_enter_fixture(cx: &mut TestAppContext) -> Fixture {
    fixture_with(cx, |state| {
        let root = std::path::PathBuf::from(&state.home);
        let b = root.join("chain/a/b");
        fs::create_dir_all(&b).unwrap();
        fs::write(root.join("chain/.dot"), "").unwrap();
        fs::write(root.join("chain/a/ghost.txt"), "").unwrap();
        fs::write(b.join("x.txt"), "").unwrap();
        fs::write(b.join("y.txt"), "").unwrap();
        let mut hidden = explorer_gpui::domain::manual_hidden::ManualHidden::default();
        hidden.hide(&s(&root.join("chain/a")), ["ghost.txt"]);
        state.manual_hidden = Arc::new(hidden);
        state.settings.auto_enter_single_subdir = true;
    })
}

/// Opening a folder whose only visible entry is a folder lands at the end
/// of that chain in one step, with an info toast; a dot-file or a manually
/// hidden name does not count (`visibleEntriesFor`). Back undoes the whole
/// jump, and Up does not descend straight back (C:ecf6c33c2).
#[gpui_kit::test]
fn opening_a_lone_subfolder_chain_lands_at_its_end(cx: &mut TestAppContext) {
    let fx = auto_enter_fixture(cx);
    let toasts = record_toasts(cx, &fx);
    select(cx, &fx, "c");
    keys(cx, &fx, "enter");
    let b = fx.root.join("chain/a/b");
    assert_eq!(path(cx, &fx), s(&b), "the view jumps past chain and a");
    assert_eq!(names(cx, &fx), ["x.txt", "y.txt"]);
    assert_eq!(
        toasts.borrow().as_slice(),
        [(
            ToastKind::Info,
            "Entered b (skipped 2 subfolders)".to_string()
        )]
    );
    keys(cx, &fx, "ctrl-alt-left");
    assert_eq!(path(cx, &fx), s(&fx.root), "one Back undoes the jump");
    keys(cx, &fx, "ctrl-alt-right");
    assert_eq!(path(cx, &fx), s(&b), "Forward does not descend again");
    keys(cx, &fx, "ctrl-alt-up");
    assert_eq!(
        path(cx, &fx),
        s(&fx.root.join("chain/a")),
        "Up shows the parent, not its lone child again"
    );
    assert_eq!(toasts.borrow().len(), 1, "only the descent toasted");
}

/// A breadcrumb jumps to exactly the folder it names (C:3527762c7).
#[gpui_kit::test]
fn a_breadcrumb_shows_its_folder_without_descending(cx: &mut TestAppContext) {
    let fx = auto_enter_fixture(cx);
    select(cx, &fx, "c");
    keys(cx, &fx, "enter");
    assert_eq!(path(cx, &fx), s(&fx.root.join("chain/a/b")));
    // The crumbs after the home anchor: chain, a, b.
    cx.update_window(fx.handle, |_, w, cx| w.click("crumb-0", cx))
        .unwrap();
    settle(cx, &fx);
    assert_eq!(path(cx, &fx), s(&fx.root.join("chain")));
    assert_eq!(names(cx, &fx), ["a"]);
}

/// A:080 (`fix/breadcrumb-caret-spacing`: caret padding `4px 2px`, crumb gap
/// 0) and A:145 (`tauri-5hlj`: the root crumb is an icon, not a literal "/"
/// before a ">"): each caret is its 12px chevron plus 2px a side, the crumb
/// follows it with no gap, the next caret follows that crumb with none, and
/// the anchor draws an icon with no text, so no crumb reads "/".
#[gpui_kit::test]
fn breadcrumbs_pack_tight_behind_an_icon_root(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let inner = fx.root.join("alpha/inner");
    fs::create_dir_all(&inner).unwrap();
    let inner = s(&inner);
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&inner, cx));
    settle(cx, &fx);
    let caret = |cx: &mut TestAppContext, i: usize| find_bounds(cx, &fx, ("crumb-caret", i));
    let crumb = |cx: &mut TestAppContext, i: usize| find_bounds(cx, &fx, format!("crumb-{i}"));
    let (c0, k1) = (caret(cx, 0), caret(cx, 1));
    assert!(
        near(c0.size.width, px(16.), 0.5) && near(c0.size.height, px(20.), 0.5),
        "a 12px chevron in 4px/2px padding: {c0:?}"
    );
    let (a0, a1) = (crumb(cx, 0), crumb(cx, 1));
    assert!(
        near(a0.left(), c0.right(), 0.5),
        "the crumb follows its caret with no gap: {c0:?} {a0:?}"
    );
    assert!(
        near(k1.left(), a0.right(), 0.5),
        "the next caret follows the crumb with no gap: {a0:?} {k1:?}"
    );
    assert!(near(a1.left(), k1.right(), 0.5), "{k1:?} {a1:?}");
    let anchor = find_bounds(cx, &fx, "crumb-anchor");
    assert!(
        near(c0.left(), anchor.right(), 0.5),
        "the first caret follows the root: {anchor:?} {c0:?}"
    );
    assert!(
        texts_in(cx, &fx, "crumb-anchor").is_empty() && near(anchor.size.width, px(22.), 0.5),
        "the root is a 14px icon in 4px padding, not text: {anchor:?}"
    );
    let bar = texts_in(cx, &fx, "breadcrumbs");
    assert!(
        bar.iter().all(|t| !t.contains('/')),
        "no literal slash in the bar: {bar:?}"
    );
}

/// PIX-4(i): a crumb caret draws `NavigationBar.svelte`'s `.chevron-icon`
/// (`M3 2L6 5L3 8` on a 10-unit view in a 12px box, a 1.5-unit round
/// stroke) in `--text-tertiary`: at 140% (17 device px) its ink is 7
/// columns by 13 rows starting 4px into the box, as WebKit draws it in the
/// main-details capture (x157-163, y22-34). The kit's chevron was 6 by 11,
/// lighter (about half the ink) and 1-2px right.
#[gpui_kit::test]
fn the_crumb_caret_draws_the_webviews_chevron(cx: &mut TestAppContext) {
    use explorer_gpui::ui::icons::{rasterise, Artwork};
    let fx = fixture(cx);
    let inner = fx.root.join("alpha");
    fs::create_dir_all(&inner).unwrap();
    let inner = s(&inner);
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&inner, cx));
    settle(cx, &fx);
    let tertiary = cx.read(|cx| explorer_gpui::ui::theme::Tokens::get(cx).c(|t| t.text_tertiary));
    let colours: Vec<gpui_kit::Hsla> = cx
        .update_window(fx.handle, |_, w, _| {
            let caret = w.find(("crumb-caret", 0usize)).bounds();
            let scale = w.scale_factor();
            w.painted_monochrome_sprites()
                .into_iter()
                .filter(|s| {
                    let c = s.bounds.center();
                    caret.contains(&gpui_kit::point(px(c.x.0 / scale), px(c.y.0 / scale)))
                })
                .map(|s| s.color)
                .collect()
        })
        .unwrap();
    assert_eq!(colours, [tertiary], "one chevron in --text-tertiary");
    let art = Artwork::Markup {
        key: "crumb-chevron".into(),
        svg: explorer_gpui::ui::workspace::CRUMB_CHEVRON.into(),
    };
    let image = cx.update(|cx| rasterise(&art, 17, cx)).expect("drawn");
    let bytes = image.as_bytes(0).unwrap();
    let alpha = |x: usize, y: usize| bytes[4 * (y * 17 + x) + 3];
    // The capture's threshold: 40 of the glyph's 97 levels over the bar.
    let inked = |x: usize, y: usize| alpha(x, y) > 105;
    let cols: Vec<usize> = (0..17).filter(|&x| (0..17).any(|y| inked(x, y))).collect();
    let rows: Vec<usize> = (0..17).filter(|&y| (0..17).any(|x| inked(x, y))).collect();
    let ink: u32 = (0..17)
        .flat_map(|y| (0..17).map(move |x| (x, y)))
        .map(|(x, y)| alpha(x, y) as u32)
        .sum();
    assert!(
        (cols.len() as i32 - 7).abs() <= 1 && (rows.len() as i32 - 13).abs() <= 1,
        "ink {} x {}: {cols:?} {rows:?}",
        cols.len(),
        rows.len()
    );
    assert!((3..=5).contains(&cols[0]), "starts 4px in: {cols:?}");
    assert!(ink > 25 * 255, "a 1.5-unit stroke: {ink}");
}

/// A:031 (`fix/recent-folders-hover-height`: the row's remove button must
/// not push a long name onto two lines): a Recent row whose folder has a
/// very long name keeps the one-line height of a short one, truncating the
/// name inside the row, and pointing at it (which draws the overlaid remove
/// cross) changes neither.
#[gpui_kit::test]
fn a_long_recent_name_stays_on_one_line_hovered_or_not(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let long = "a very long folder name ".repeat(8).trim_end().to_string();
    let (longer, short) = (fx.root.join(&long), fx.root.join("short"));
    for d in [&longer, &short] {
        fs::create_dir(d).unwrap();
    }
    let now = AppState::now_ms();
    cx.update(|cx| {
        AppState::update_store(cx, |st| {
            for d in [&longer, &short] {
                for age in [3, 2, 1, 0] {
                    st.record_access(&s(d), now - age * 3_600_000);
                }
            }
        })
    });
    keys(cx, &fx, "f5");
    let labels = sidebar_recent(cx);
    let row_of = |name: &str| labels.iter().position(|l| l == name).expect(name);
    let (long_id, short_id) = (
        format!("side-Recent-{}", row_of(&long)),
        format!("side-Recent-{}", row_of("short")),
    );
    let short_row = find_bounds(cx, &fx, short_id);
    let before = find_bounds(cx, &fx, long_id.clone());
    assert!(
        near(before.size.height, short_row.size.height, 0.5),
        "one line like a short name: {before:?} vs {short_row:?}"
    );
    let name = |cx: &mut TestAppContext| {
        with_window(cx, &fx, |w, _| {
            let want = ElementId::from(SharedString::from(long_id.clone()));
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|t| t.path().contains(&want) && t.visible())
                .map(|t| t.bounds())
        })
        .expect("the name is drawn")
    };
    let text = name(cx);
    assert!(
        text.size.height < px(24.) && text.right() <= before.right(),
        "truncated inside the row: {text:?} in {before:?}"
    );
    cx.update_window(fx.handle, |_, w, cx| {
        use gpui_kit::InputEvent as _;
        w.dispatch_event(
            gpui_kit::MouseMoveEvent {
                position: before.center(),
                pressed_button: None,
                modifiers: gpui_kit::Modifiers::default(),
            }
            .to_platform_input(),
            cx,
        );
    })
    .unwrap();
    settle(cx, &fx);
    assert_eq!(
        find_bounds(cx, &fx, long_id.clone()),
        before,
        "the hovered row keeps its box"
    );
    assert_eq!(name(cx), text, "and its text");
}

/// With the setting off (the default) a lone subfolder is just shown.
#[gpui_kit::test]
fn auto_enter_is_off_by_default(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::create_dir_all(fx.root.join("solo/inner")).unwrap();
    let solo = s(&fx.root.join("solo"));
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&solo, cx));
    settle(cx, &fx);
    assert_eq!(path(cx, &fx), solo);
}

/// A move made while a descent is still being read wins: the descent is
/// dropped, never landing after it (`trace !== activeLoad`).
#[gpui_kit::test]
fn a_move_during_a_descent_supersedes_it(cx: &mut TestAppContext) {
    let fx = auto_enter_fixture(cx);
    let chain = s(&fx.root.join("chain"));
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    pane.update(cx, |p, cx| {
        p.navigate(&chain, cx);
        p.up(cx);
    });
    settle(cx, &fx);
    let parent = explorer_gpui::domain::paths::parent(&s(&fx.root)).unwrap();
    assert_eq!(path(cx, &fx), parent);
}

/// Back during a descent wins: the descent is dropped, never landing after
/// the move (`trace !== activeLoad`).
#[gpui_kit::test]
fn back_during_a_descent_supersedes_it(cx: &mut TestAppContext) {
    let fx = auto_enter_fixture(cx);
    let chain = s(&fx.root.join("chain"));
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    pane.update(cx, |p, cx| p.navigate_exact(&chain, cx));
    settle(cx, &fx);
    pane.update(cx, |p, cx| {
        p.navigate(&s(&fx.root.join("chain/a")), cx);
        p.back(cx);
    });
    settle(cx, &fx);
    // The descent is dropped, so Back leaves `chain` for the entry before it.
    assert_eq!(path(cx, &fx), s(&fx.root));
}

/// Jumping to a history entry during a descent wins the same way.
#[gpui_kit::test]
fn a_history_jump_during_a_descent_supersedes_it(cx: &mut TestAppContext) {
    let fx = auto_enter_fixture(cx);
    let chain = s(&fx.root.join("chain"));
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    pane.update(cx, |p, cx| p.navigate_exact(&chain, cx));
    settle(cx, &fx);
    pane.update(cx, |p, cx| {
        p.navigate(&s(&fx.root.join("chain/a")), cx);
        p.go_to_history(0, cx);
    });
    settle(cx, &fx);
    assert_eq!(path(cx, &fx), s(&fx.root));
}

/// Going to the folder already shown (the address bar, a bookmark) selects
/// its first entry again, as a fresh listing does; a selection made while
/// that listing loads is kept (`navigateInternal`'s `isSeeded`; polish #32).
#[gpui_kit::test]
fn going_to_the_folder_shown_selects_its_first_entry_again(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    select(cx, &fx, "n");
    assert_eq!(selected(cx, &fx), ["notes.txt"]);
    let root = s(&fx.root);
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&root, cx));
    settle(cx, &fx);
    assert_eq!(selected(cx, &fx), ["alpha"]);
    assert!(!pane(cx, &fx, |st| st.can_go_back()), "no history entry");

    let zeta = s(&fx.root.join("zeta.md"));
    let pane_view = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    pane_view.update(cx, |p, cx| {
        p.navigate(&root, cx);
        p.state.selection.select_only(zeta.clone());
    });
    settle(cx, &fx);
    assert_eq!(selected(cx, &fx), ["zeta.md"], "a newer choice wins");
}

/// `windows-fixes.spec.ts`: List and Tiles have no sort headers, so they
/// list by name, ascending, whatever the folder's Details sort; Details
/// keeps its own.
#[gpui_kit::test]
fn list_and_tiles_always_sort_by_name(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::ViewDetails);
    run(cx, &fx, CommandId::SortByName);
    assert_eq!(names(cx, &fx), ["beta", "alpha", "zeta.md", "notes.txt"]);
    for view in [CommandId::ViewList, CommandId::ViewTiles] {
        run(cx, &fx, view);
        assert_eq!(
            names(cx, &fx),
            ["alpha", "beta", "notes.txt", "zeta.md"],
            "{view:?}"
        );
    }
    run(cx, &fx, CommandId::ViewDetails);
    assert_eq!(names(cx, &fx), ["beta", "alpha", "zeta.md", "notes.txt"]);
}

/// The history popup closes on a resize, not when the window takes the
/// keyboard: GPUI runs its bounds observers on every activation change,
/// and on Wayland the right press that opened it can bring the keyboard in.
#[gpui_kit::test]
fn the_history_menu_survives_the_window_taking_focus(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = s(&fx.root.join("alpha"));
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&alpha, cx));
    settle(cx, &fx);
    assert!(!with_window(cx, &fx, |w, _| w.is_window_active()));
    with_window(cx, &fx, |w, cx| w.right_click("back", cx));
    settle(cx, &fx);
    assert!(fx.ws.read_with(cx, |ws, _| ws.history_menu_open()));
    with_window(cx, &fx, |w, _| w.activate_window());
    settle(cx, &fx);
    assert!(with_window(cx, &fx, |w, _| w.is_window_active()));
    assert!(
        fx.ws.read_with(cx, |ws, _| ws.history_menu_open()),
        "the window taking the keyboard is not a resize"
    );
    gpui_kit::VisualTestContext::from_window(fx.handle, cx)
        .simulate_resize(size(px(900.), px(600.)));
    settle(cx, &fx);
    assert!(!fx.ws.read_with(cx, |ws, _| ws.history_menu_open()));
}

/// `windows-fixes.spec.ts`: right-clicking Back lists the pane's whole
/// history newest first with the current slot checked; a row jumps there
/// and the history keeps its slots (`NavigationHistoryMenu.svelte`).
#[gpui_kit::test]
fn right_clicking_back_lists_the_history_and_a_row_jumps(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let (alpha, inner) = (fx.root.join("alpha"), fx.root.join("alpha/inner"));
    fs::create_dir(&inner).unwrap();
    for p in [&alpha, &inner] {
        let p = s(p);
        fx.ws.update(cx, |ws, cx| ws.navigate_active(&p, cx));
        settle(cx, &fx);
    }
    with_window(cx, &fx, |w, cx| w.right_click("back", cx));
    settle(cx, &fx);
    assert!(fx.ws.read_with(cx, |ws, _| ws.history_menu_open()));
    let rows = texts_in(cx, &fx, "history-menu");
    let root_name = explorer_gpui::domain::paths::basename(&s(&fx.root)).to_string();
    let named: Vec<&String> = rows
        .iter()
        .filter(|t| ["inner", "alpha", root_name.as_str()].contains(&t.as_str()))
        .collect();
    assert_eq!(
        named,
        ["inner", "alpha", &root_name],
        "newest first: {rows:?}"
    );
    let checked = with_window(cx, &fx, |w, _| {
        w.within(ElementId::from(("history-item", 2usize)))
            .try_find("history-check")
            .is_some()
    });
    assert!(checked, "the current slot is checked");
    // Each row spans the menu; the menu stays inside the window.
    let surface = with_window(cx, &fx, |w, _| {
        let menu = common::layout::Rect::of(w.find("history-menu").bounds());
        common::layout::collect(
            w,
            "history menu",
            &["history-menu"],
            menu,
            common::layout::Axis::Y,
            |id| {
                if id.starts_with("history-item") {
                    Some(common::layout::Role::Item)
                } else if id == "history-check" {
                    Some(common::layout::Role::Part)
                } else {
                    None
                }
            },
        )
    });
    assert_eq!(
        surface
            .nodes
            .iter()
            .filter(|n| n.role == common::layout::Role::Item)
            .count(),
        3
    );
    common::layout::assert_clean(&surface, "history menu");
    let (menu, window) = with_window(cx, &fx, |w, _| {
        (w.find("history-menu").bounds(), w.viewport_size())
    });
    for i in 0..3usize {
        let row = with_window(cx, &fx, |w, _| {
            w.find(ElementId::from(("history-item", i))).bounds()
        });
        assert!(
            near(row.size.width, menu.size.width - px(10.), 1.0),
            "row {i} spans the menu: {row:?} in {menu:?}"
        );
    }
    assert!(menu.right() <= window.width && menu.left() >= px(0.));
    with_window(cx, &fx, |w, cx| {
        w.click(ElementId::from(("history-item", 0usize)), cx)
    });
    settle(cx, &fx);
    assert_eq!(path(cx, &fx), s(&fx.root), "jumped to the oldest slot");
    assert!(!fx.ws.read_with(cx, |ws, _| ws.history_menu_open()));
    keys(cx, &fx, "ctrl-alt-right");
    assert_eq!(path(cx, &fx), s(&alpha), "the later slots remain");
}

// ── Batch KIT-B: small menus, the Go back button and tooltips ─────────────

/// The top paint at `p` (window px), if a solid one.
fn top_solid(cx: &mut TestAppContext, fx: &Fixture, p: (f32, f32)) -> Option<gpui_kit::Hsla> {
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    match common::paint::top_paint(&quads, scale, point(p.0, p.1)) {
        Some(common::paint::Paint::Solid(c)) => Some(c),
        _ => None,
    }
}

fn menu_ring(cx: &mut TestAppContext, fx: &Fixture) -> Option<Bounds<Pixels>> {
    with_window(cx, fx, |w, _| {
        w.try_find("menu-focus-ring").map(|e| e.bounds())
    })
}

fn menu_open(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    with_window(cx, fx, |w, _| w.try_find("popup-menu").is_some())
}

/// KIT-5: the Bookmarks header opens `SidebarSectionMenu.svelte`'s
/// `.section-menu` at the pointer, not the kit's popup: at least 180px, a
/// 4px padding inside a 1px `--divider` edge on `--background-card`, rows
/// 6px/10px at 13px (27.7px: a button's normal line), Restore default
/// folders disabled while no folder is hidden. Its choice runs through the
/// sidebar; Escape and a press outside close it and give the keys back to
/// the list; the keyboard steps it with the visible ring.
#[gpui_kit::test]
fn the_bookmarks_header_opens_the_webviews_section_menu(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let header = find_bounds(cx, &fx, "side-header-Bookmarks");
    with_window(cx, &fx, |w, cx| w.right_click("side-header-Bookmarks", cx));
    settle(cx, &fx);
    let menu = find_bounds(cx, &fx, "popup-menu");
    assert!(
        near(menu.left(), header.center().x, 1.0) && near(menu.top(), header.center().y, 1.0),
        "at the pointer: {menu:?}, header {header:?}"
    );
    assert!(menu.size.width >= px(180.), "180px minimum: {menu:?}");
    let row = with_window(cx, &fx, |w, _| w.within("popup-menu").find(0usize).bounds());
    assert!(
        near(row.size.height, px(12. + 13. * 1.21), 1.0),
        "6px padding around a 13px line: {row:?}"
    );
    assert!(
        near(row.left(), menu.left() + px(5.), 0.5)
            && near(row.right(), menu.right() - px(5.), 0.5),
        "rows span the menu inside its 4px padding and 1px edge: {row:?} in {menu:?}"
    );
    assert_eq!(texts_in(cx, &fx, "popup-menu"), ["Restore default folders"]);
    let tk = cx.read(explorer_gpui::ui::theme::Tokens::get);
    let mid = f32::from(menu.center().y);
    let card = top_solid(cx, &fx, (f32::from(menu.left()) + 3., mid));
    assert!(
        card.is_some_and(|c| common::paint::same(c, tk.c(|t| t.card.over(t.background)))),
        "--background-card: {card:?}"
    );
    let edge = top_solid(cx, &fx, (f32::from(menu.left()) + 0.5, mid));
    assert!(
        edge.is_some_and(|c| {
            common::paint::same(c, tk.c(|t| t.divider.over(t.card.over(t.background))))
        }),
        "--divider edge: {edge:?}"
    );
    // Disabled while nothing is hidden: a click runs nothing.
    with_window(cx, &fx, |w, cx| w.within("popup-menu").click(0usize, cx));
    settle(cx, &fx);
    assert!(menu_open(cx, &fx), "a disabled row leaves the menu open");
    assert!(menu_ring(cx, &fx).is_none(), "a pointer menu rings nothing");
    press(cx, &fx, "escape");
    assert!(!menu_open(cx, &fx), "Escape closes it");
    select(cx, &fx, "no");
    assert_eq!(
        selected(cx, &fx),
        ["notes.txt"],
        "the list has the keys back"
    );

    // Hide Downloads through its row's menu, then restore it from the
    // keyboard: Down rings the row, Enter chooses it.
    let first_row =
        |cx: &mut TestAppContext| texts_in(cx, &fx, "side-Bookmarks-0").into_iter().next();
    with_window(cx, &fx, |w, cx| w.right_click("side-Bookmarks-0", cx));
    settle(cx, &fx);
    assert_eq!(texts_in(cx, &fx, "popup-menu"), ["Remove from Bookmarks"]);
    with_window(cx, &fx, |w, cx| w.within("popup-menu").click(0usize, cx));
    settle(cx, &fx);
    assert_eq!(first_row(cx).as_deref(), Some("Documents"));
    with_window(cx, &fx, |w, cx| w.right_click("side-header-Bookmarks", cx));
    settle(cx, &fx);
    keys(cx, &fx, "down");
    let row = with_window(cx, &fx, |w, _| w.within("popup-menu").find(0usize).bounds());
    assert_eq!(menu_ring(cx, &fx), Some(row), "Down rings the first row");
    keys(cx, &fx, "enter");
    assert!(!menu_open(cx, &fx), "a choice closes the menu");
    assert_eq!(first_row(cx).as_deref(), Some("Downloads"), "restored");

    // A press outside closes it and chooses nothing.
    with_window(cx, &fx, |w, cx| w.right_click("side-Bookmarks-0", cx));
    settle(cx, &fx);
    assert!(menu_open(cx, &fx));
    with_window(cx, &fx, |w, cx| {
        w.click(entry_id(&fx.root.join("zeta.md")), cx)
    });
    settle(cx, &fx);
    assert!(!menu_open(cx, &fx), "an outside press closes it");
    assert_eq!(
        first_row(cx).as_deref(),
        Some("Downloads"),
        "and runs nothing"
    );
}

/// KIT-5: `RecentCountMenu.svelte`: a "Show recent items" label in its
/// own case (not the file menu's upper-case section label), the choices,
/// the current one checked in the 12px check column, rows hovering to
/// `--subtle-fill-secondary`; a choice sets `recentItemsCount`.
#[gpui_kit::test]
fn the_recent_header_menu_lists_the_counts_and_sets_one(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("beta/doc.txt"), "x").unwrap();
    select(cx, &fx, "b");
    keys(cx, &fx, "enter");
    select(cx, &fx, "d");
    keys(cx, &fx, "enter");
    assert_eq!(sidebar_recent(cx), ["beta"]);
    let current = cx.read(|cx| AppState::get(cx).settings.recent_items_count);
    with_window(cx, &fx, |w, cx| w.right_click("side-header-Recent", cx));
    settle(cx, &fx);
    let choices = explorer_gpui::domain::settings::recent_count_choices(current);
    let mut want = vec!["Show recent items".to_string()];
    want.extend(choices.iter().map(|n| n.to_string()));
    assert_eq!(texts_in(cx, &fx, "popup-menu"), want);
    let check = |cx: &mut TestAppContext, ix: usize| {
        with_window(cx, &fx, |w, _| {
            w.within("popup-menu")
                .try_find(("menu-check", ix))
                .map(|e| e.bounds())
        })
    };
    let lead = check(cx, 1).expect("the check column");
    assert!(near(lead.size.width, px(12.), 0.5), "12px: {lead:?}");
    let pick = choices.iter().position(|&n| n != current).unwrap() + 1;
    let row = with_window(cx, &fx, |w, _| w.within("popup-menu").find(pick).bounds());
    with_window(cx, &fx, |w, cx| w.within("popup-menu").hover(pick, cx));
    settle(cx, &fx);
    let tk = cx.read(explorer_gpui::ui::theme::Tokens::get);
    let lit = top_solid(
        cx,
        &fx,
        (f32::from(row.right()) - 4., f32::from(row.center().y)),
    );
    assert!(
        lit.is_some_and(|c| common::paint::same(
            c,
            tk.c(|t| t.hover.over(t.card.over(t.background)))
        )),
        "hover: {lit:?}"
    );
    with_window(cx, &fx, |w, cx| w.within("popup-menu").click(pick, cx));
    settle(cx, &fx);
    assert!(!menu_open(cx, &fx));
    assert_eq!(
        cx.read(|cx| AppState::get(cx).settings.recent_items_count),
        choices[pick - 1]
    );
}

/// KIT-7: an unreadable folder's Go back is the `.go-up-button` pill, as
/// under an empty folder: chevron and label, 6px/14px padding, the medium
/// radius, `--control-fill` inside `--control-stroke`; it goes back.
#[gpui_kit::test]
fn a_failed_listing_offers_the_go_up_pill(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let gone = fx.root.join("alpha");
    let typed = s(&gone);
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |p, cx| p.navigate(&typed, cx))
    });
    settle(cx, &fx);
    fs::remove_dir(&gone).unwrap();
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane()
            .update(cx, |p, cx| p.navigate(&s(&gone.join("missing")), cx))
    });
    settle(cx, &fx);
    let button = found(cx, &fx, "go-back").expect("Go back on the error");
    assert_eq!(texts_in(cx, &fx, "go-back"), ["Go back"]);
    let height = f32::from(button.size.height);
    assert!(
        (12. + 13. * 1.21 + 2. - 1.0..=12. + 13. * 1.21 + 2. + 1.0).contains(&height),
        "6px padding, a 13px line, 1px edges: {height}"
    );
    let tk = cx.read(explorer_gpui::ui::theme::Tokens::get);
    // Away from the pill, so it shows its rest fill.
    cx.update_window(fx.handle, |_, w, cx| w.hover("sidebar", cx))
        .unwrap();
    settle(cx, &fx);
    let mid = f32::from(button.center().y);
    let fill = top_solid(cx, &fx, (f32::from(button.right()) - 4., mid));
    assert!(
        fill.is_some_and(|c| common::paint::same(c, tk.c(|t| t.control_fill))),
        "--control-fill: {fill:?}"
    );
    let edge = top_solid(cx, &fx, (f32::from(button.right()) - 0.5, mid));
    assert!(
        edge.is_some_and(|c| common::paint::same(c, tk.c(|t| t.control_stroke))),
        "--control-stroke: {edge:?}"
    );
    cx.update_window(fx.handle, |_, w, cx| w.click("go-back", cx))
        .unwrap();
    settle(cx, &fx);
    assert_eq!(
        path(cx, &fx),
        s(&fx.root),
        "back to where the user came from"
    );
}

/// `ExplorerPane.svelte`'s `prepareNavigationFocus`: a listing with no
/// cursor entry (an empty folder, a filter matching nothing) puts the page's
/// focus on the pane section. Its `:focus-visible` outline is computed but
/// never seen: the section's own children cover the 2px inset (DOM probe
/// run `2026-12-19-022458`; pixel run `2026-12-19-030333` shows no ring
/// at any pane edge). The visible outcome is no ring, the pane's keys still
/// working, and nothing else losing the keyboard; here the list keeps it.
mod empty_listing_focus {
    use super::*;

    fn empty_dir(fx: &Fixture) -> std::path::PathBuf {
        let empty = fx.root.join("empty");
        fs::create_dir(&empty).unwrap();
        empty
    }

    fn go(cx: &mut TestAppContext, fx: &Fixture, path: &std::path::Path) {
        fx.ws.update(cx, |ws, cx| {
            ws.active_pane()
                .update(cx, |p, cx| p.navigate(&s(path), cx))
        });
        settle(cx, fx);
    }

    fn ringed(cx: &mut TestAppContext, fx: &Fixture) -> bool {
        found(cx, fx, "pane-section-ring").is_some()
    }

    #[gpui_kit::test]
    fn an_empty_listing_draws_no_section_ring_as_the_webviews_covered_outline(
        cx: &mut TestAppContext,
    ) {
        let fx = fixture(cx);
        let empty = empty_dir(&fx);
        keys(cx, &fx, "down");
        go(cx, &fx, &empty);
        assert!(!ringed(cx, &fx), "an empty folder reached by keyboard");
        go(cx, &fx, &fx.root.clone());
        fx.ws.update(cx, |ws, cx| {
            ws.active_pane()
                .update(cx, |p, cx| p.set_filter("no-such-entry-zzz", cx))
        });
        settle(cx, &fx);
        assert!(!ringed(cx, &fx), "a filter matching nothing");
    }

    #[gpui_kit::test]
    fn keys_still_run_once_in_an_empty_folder(cx: &mut TestAppContext) {
        let fx = fixture(cx);
        let empty = empty_dir(&fx);
        go(cx, &fx, &empty);
        // A list-only key (yazi Left): it works only while the list holds
        // the keyboard, and goes up once, not twice.
        keys(cx, &fx, "left");
        assert_eq!(path(cx, &fx), s(&fx.root), "Left went up once");
    }

    #[gpui_kit::test]
    fn a_focused_input_keeps_the_keyboard_when_an_empty_folder_opens(cx: &mut TestAppContext) {
        let fx = fixture(cx);
        let empty = empty_dir(&fx);
        keys(cx, &fx, "ctrl-l");
        assert!(fx.ws.read_with(cx, |ws, cx| ws.address_field(cx).is_some()));
        go(cx, &fx, &empty);
        assert!(!ringed(cx, &fx), "the address bar holds the keyboard");
        type_text(cx, &fx, "x");
        assert!(
            fx.ws
                .read_with(cx, |ws, cx| ws.address_field(cx))
                .is_some_and(|(text, _)| text.contains('x')),
            "typing still reaches the field"
        );
    }
}

/// KIT-B-R5: the Go back pill is a `<button>`: a Tab stop in the pane's
/// order where the rows would be (Shift+Tab from the list lands on it,
/// again on the navigation bar's last button, Tab comes back), its
/// `:focus-visible` ring only from the keyboard, Enter pressing it on its
/// press and Space on its release, the keyboard back on the list after.
#[gpui_kit::test]
fn the_go_back_pill_takes_the_keyboard_as_a_button(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let empty = fx.root.join("empty");
    fs::create_dir(&empty).unwrap();
    let open_empty = |cx: &mut TestAppContext| {
        fx.ws.update(cx, |ws, cx| {
            ws.active_pane()
                .update(cx, |p, cx| p.navigate(&s(&empty), cx))
        });
        settle(cx, &fx);
        assert!(
            found(cx, &fx, "go-back").is_some(),
            "the empty folder's pill"
        );
    };
    let ring = |cx: &mut TestAppContext| {
        cx.update_window(fx.handle, |_, w, _| {
            w.within("go-back")
                .try_find("button-focus-ring")
                .map(|e| e.bounds())
        })
        .unwrap()
    };
    open_empty(cx);
    // A pointer press in the folder: the list has the keys, no ring.
    cx.update_window(fx.handle, |_, w, cx| w.click("empty-state", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(ring(cx).is_none());
    keys(cx, &fx, "shift-tab");
    let pill = found(cx, &fx, "go-back").unwrap();
    let r = ring(cx).expect("Shift+Tab from the list focuses the pill, with its ring");
    // The page's `:focus-visible`: 2px inset (offset -2px), so the ring is
    // the pill's own box.
    assert!(
        (r.origin.x - pill.origin.x).abs() <= px(0.5)
            && (r.size.width - pill.size.width).abs() <= px(0.5),
        "{r:?} on {pill:?}"
    );
    keys(cx, &fx, "shift-tab");
    assert!(ring(cx).is_none(), "Shift+Tab moves on");
    assert!(
        with_window(cx, &fx, |w, _| w
            .within("nav-bar")
            .try_find("control-ring")
            .is_some()),
        "to the navigation bar's last stop, its last crumb"
    );
    keys(cx, &fx, "tab");
    assert!(ring(cx).is_some(), "Tab comes back to the pill");
    // The empty state with the ringed pill holds the layout invariants.
    for zoom in [100f32, 150.] {
        cx.update(|cx| AppState::update_settings(cx, |st| st.zoom_level = zoom as f64));
        settle(cx, &fx);
        assert!(ring(cx).is_some(), "{zoom}%: still ringed");
        let surface = with_window(cx, &fx, |w, _| {
            use common::layout::{self, Axis, Rect, Role};
            let area = Rect::of(w.find("empty-state").bounds());
            layout::collect(
                w,
                "empty state",
                &["empty-state"],
                area,
                Axis::Y,
                |id| match id {
                    "go-back" | "empty-state-glyph" => Some(Role::Item),
                    "button-focus-ring" => Some(Role::Part),
                    _ => None,
                },
            )
        });
        assert_eq!(
            surface
                .nodes
                .iter()
                .filter(|n| n.role == common::layout::Role::Part)
                .count(),
            1,
            "{zoom}%: the ring observed"
        );
        common::layout::assert_clean(&surface, &format!("empty state at {zoom}%"));
    }
    cx.update(|cx| AppState::update_settings(cx, |st| st.zoom_level = 100.));
    settle(cx, &fx);
    keys(cx, &fx, "enter");
    assert_eq!(path(cx, &fx), s(&fx.root), "Enter goes back");
    // Type-ahead is the list's own key handling: the keyboard is back on
    // the list, not on the pill that left with the empty folder.
    select(cx, &fx, "z");
    assert_eq!(
        selected(cx, &fx),
        ["zeta.md"],
        "the keyboard is back on the list"
    );

    // Space presses on its release, once; a Space armed before the pill
    // lost focus presses nothing when it comes back (`button_keys`).
    open_empty(cx);
    cx.update_window(fx.handle, |_, w, cx| w.click("empty-state", cx))
        .unwrap();
    settle(cx, &fx);
    keys(cx, &fx, "shift-tab");
    assert!(ring(cx).is_some());
    let space = |cx: &mut TestAppContext, down: bool| {
        let keystroke = gpui_kit::Keystroke::parse("space").unwrap();
        with_window(cx, &fx, |w, cx| {
            let event = if down {
                gpui_kit::InputEvent::to_platform_input(gpui_kit::KeyDownEvent {
                    keystroke,
                    is_held: false,
                    prefer_character_input: false,
                })
            } else {
                gpui_kit::InputEvent::to_platform_input(gpui_kit::KeyUpEvent { keystroke })
            };
            w.dispatch_event(event, cx);
        });
        settle(cx, &fx);
    };
    space(cx, true);
    keys(cx, &fx, "shift-tab");
    keys(cx, &fx, "tab");
    assert!(ring(cx).is_some(), "back on the pill");
    space(cx, false);
    assert_eq!(path(cx, &fx), s(&empty), "a Space armed before a blur");
    space(cx, true);
    assert_eq!(path(cx, &fx), s(&empty), "Space's press only arms it");
    space(cx, false);
    assert_eq!(path(cx, &fx), s(&fx.root), "its release goes back");
}

/// KIT-C1-R3: an empty folder has no row, so no row stop
/// (`FileItem.svelte`'s roving `tabindex=0` lives on a row): Tab from the
/// Go back pill moves on to the next control instead of landing on the
/// list, and Shift+Tab comes back to the pill.
#[gpui_kit::test]
fn tab_from_the_go_back_pill_passes_the_empty_list(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    // Focus events reach an active window only, as a user's keys do.
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    let empty = fx.root.join("empty");
    fs::create_dir(&empty).unwrap();
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane()
            .update(cx, |p, cx| p.navigate(&s(&empty), cx))
    });
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| w.click("empty-state", cx))
        .unwrap();
    settle(cx, &fx);
    let pill_ring = |cx: &mut TestAppContext| {
        cx.update_window(fx.handle, |_, w, _| {
            w.within("go-back").try_find("button-focus-ring").is_some()
        })
        .unwrap()
    };
    let on_list = |cx: &mut TestAppContext| {
        let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
        with_window(cx, &fx, |w, cx| {
            pane.read(cx).focus_handle_ref().is_focused(w)
        })
    };
    keys(cx, &fx, "shift-tab");
    assert!(pill_ring(cx), "Shift+Tab from the list reaches the pill");
    keys(cx, &fx, "tab");
    assert!(!pill_ring(cx), "Tab leaves the pill");
    assert!(!on_list(cx), "and passes the empty list: no row to stop on");
    keys(cx, &fx, "shift-tab");
    assert!(pill_ring(cx), "Shift+Tab comes back to the pill");
}

/// KIT-9: a toolbar button's tooltip is GTK's (the WebView's `title=`
/// under WebKitGTK), not the kit's bubble: it shows after GTK's 500ms
/// hover delay, not before; it reads the button's title on Adwaita's
/// translucent black; the pointer leaving or a press hides it.
#[gpui_kit::test]
fn a_toolbar_tooltip_is_gtks_after_its_delay_and_hides_on_leave_and_press(cx: &mut TestAppContext) {
    use explorer_gpui::ui::tooltip::LOOK;
    let fx = fixture(cx);
    let shown = |cx: &mut TestAppContext| found(cx, &fx, "tooltip");
    cx.update_window(fx.handle, |_, w, cx| w.hover("up", cx))
        .unwrap();
    settle(cx, &fx);
    cx.executor().advance_clock(Duration::from_millis(400));
    settle(cx, &fx);
    assert!(shown(cx).is_none(), "not before 500ms");
    cx.executor().advance_clock(Duration::from_millis(150));
    settle(cx, &fx);
    let tip = shown(cx).expect("shown after 500ms");
    let want = cx.read(|cx| ui::workspace::nav_tooltip(cx, CommandId::GoUp));
    assert_eq!(texts_in(cx, &fx, "tooltip-label"), [want]);
    let up = find_bounds(cx, &fx, "up");
    assert!(
        tip.top() >= up.center().y + px(LOOK.below),
        "below the pointer as GTK places it: {tip:?}, button {up:?}"
    );
    let fill = top_solid(
        cx,
        &fx,
        (f32::from(tip.left()) + 6., f32::from(tip.center().y)),
    );
    assert!(
        fill.is_some_and(|c| common::paint::same(c, explorer_gpui::ui::theme::hsla(LOOK.fill))),
        "rgba(0, 0, 0, .8): {fill:?}"
    );
    // The pointer leaves: hidden.
    cx.update_window(fx.handle, |_, w, cx| w.hover("sidebar", cx))
        .unwrap();
    settle(cx, &fx);
    assert!(shown(cx).is_none(), "leaving hides it");
    // Back, shown again, then a press hides it.
    cx.update_window(fx.handle, |_, w, cx| w.hover("up", cx))
        .unwrap();
    settle(cx, &fx);
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx, &fx);
    assert!(shown(cx).is_some());
    let at = up.center();
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_mouse_down(at, gpui_kit::MouseButton::Left, gpui_kit::Modifiers::none());
    settle(cx, &fx);
    assert!(shown(cx).is_none(), "a press hides it");
}

/// KIT-B-R2: GTK's `tooltip * { text-shadow: 0 1px black }`: the white
/// label has a black copy of itself 1px lower, painted beneath it, wrapped
/// the same way.
#[gpui_kit::test]
fn a_tooltips_label_casts_gtks_black_shadow_one_pixel_down(cx: &mut TestAppContext) {
    use explorer_gpui::ui::theme::hsla;
    use explorer_gpui::ui::tooltip::LOOK;
    let fx = fixture(cx);
    cx.update_window(fx.handle, |_, w, cx| w.hover("up", cx))
        .unwrap();
    settle(cx, &fx);
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx, &fx);
    assert!(found(cx, &fx, "tooltip").is_some(), "shown");
    let want = ElementId::from(SharedString::from("tooltip"));
    let painted = with_window(cx, &fx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| (t.text().to_string(), t.color(), t.bounds()))
            .collect::<Vec<_>>()
    });
    let [(shadow, dark, below), (label, light, at)] = painted.as_slice() else {
        panic!("the shadow, then the label over it: {painted:?}");
    };
    assert_eq!(shadow, label);
    assert!(
        common::paint::same(*dark, gpui_kit::black()),
        "black: {dark:?}"
    );
    assert!(common::paint::same(*light, hsla(LOOK.text)));
    assert_eq!(below.origin, at.origin + point(px(0.), px(1.)), "1px down");
    assert_eq!(
        below.size, at.size,
        "wrapped as the label: {below:?} {at:?}"
    );
}

/// PIX-2(o), PIX-4(o): GTK hangs its tooltip under the cursor image (the
/// WebView's tooltip-hover capture, the same in two runs: with the pointer
/// at (295, 21) over Up, the box is x235-370, y42-86): its centre 8px right
/// of the pointer, its top 21px under it, 136x45 round the 11pt label
/// (13px inside the 1px border, Pango's 17px line); kept in the window at
/// its edge.
#[gpui_kit::test]
fn a_tooltip_hangs_centred_under_the_pointer_inside_the_window(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let show_at = |cx: &mut TestAppContext, at: Point<Pixels>| {
        let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
        vcx.simulate_mouse_move(at, None, gpui_kit::Modifiers::none());
        settle(cx, &fx);
        cx.executor().advance_clock(Duration::from_millis(600));
        settle(cx, &fx);
        found(cx, &fx, "tooltip").expect("shown")
    };
    let up = find_bounds(cx, &fx, "up");
    let at = up.center();
    let tip = show_at(cx, at);
    assert!(
        (f32::from(tip.center().x) - f32::from(at.x) - 8.).abs() <= 1.,
        "centred 8px right of the pointer {at:?}: {tip:?}"
    );
    assert!(
        (f32::from(tip.top()) - f32::from(at.y) - 21.).abs() <= 1.,
        "21px under the pointer {at:?}: {tip:?}"
    );
    let label = found(cx, &fx, "tooltip-label").expect("the label");
    assert!(
        (f32::from(tip.size.height) - 45.).abs() <= 0.5
            && (f32::from(label.left() - tip.left()) - 14.).abs() <= 0.5
            && (f32::from(tip.right() - label.right()) - 14.).abs() <= 0.5,
        "14px a side round a 17px line: {tip:?} / {label:?}"
    );
    // At the window's left edge the bubble stays inside it.
    let row = find_bounds(cx, &fx, "side-Bookmarks-0");
    let edge = point(row.left() + px(2.), row.center().y);
    let tip = show_at(cx, edge);
    assert!(
        f32::from(edge.x) < f32::from(tip.size.width) / 2.,
        "the pointer is nearer the edge than half the tooltip: {tip:?}"
    );
    assert!(f32::from(tip.left()) >= 0., "inside the window: {tip:?}");
}

/// KIT-B-R11: GTK hides a tooltip on any press and shows none again until
/// the pointer leaves the widget and comes back, and none while a popup
/// menu is up. Right-clicking a bookmark row opened its menu and, 500ms
/// later, laid the row's tooltip over the menu.
#[gpui_kit::test]
fn a_press_holds_the_tooltip_until_the_pointer_leaves(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let row = "side-Bookmarks-0";
    let shown = |cx: &mut TestAppContext| found(cx, &fx, "tooltip").is_some();
    let wait = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_millis(600));
        settle(cx, &fx);
    };
    let hover = |cx: &mut TestAppContext, id: &'static str| {
        with_window(cx, &fx, |w, cx| w.hover(id, cx));
        settle(cx, &fx);
    };
    // The row has a tooltip.
    hover(cx, row);
    wait(cx);
    assert!(shown(cx), "the bookmark row's tooltip");
    hover(cx, "sidebar");
    assert!(!shown(cx));

    // Right-click as the pointer arrives: the menu, and no tooltip over it.
    hover(cx, row);
    with_window(cx, &fx, |w, cx| w.right_click(row, cx));
    settle(cx, &fx);
    wait(cx);
    assert!(menu_open(cx, &fx), "the row's menu");
    assert!(!shown(cx), "no tooltip over the open menu");
    // Closed, the pointer still on the row: still none.
    keys(cx, &fx, "escape");
    assert!(!menu_open(cx, &fx));
    hover(cx, row);
    wait(cx);
    assert!(!shown(cx), "none until the pointer leaves the row");
    // It leaves and comes back: shown again.
    hover(cx, "sidebar");
    hover(cx, row);
    wait(cx);
    assert!(shown(cx), "back after leaving");

    // A press while it shows hides it, and moving on the row brings none.
    hover(cx, "up");
    wait(cx);
    assert!(shown(cx), "the Up button's tooltip");
    with_window(cx, &fx, |w, cx| w.click("up", cx));
    settle(cx, &fx);
    hover(cx, "up");
    wait(cx);
    assert!(!shown(cx), "a press holds it while the pointer stays");
    // Another target is a fresh hover.
    hover(cx, row);
    wait(cx);
    assert!(shown(cx), "another target shows its own");

    // While a menu is up, no target shows one.
    hover(cx, "sidebar");
    with_window(cx, &fx, |w, cx| w.right_click(row, cx));
    settle(cx, &fx);
    assert!(menu_open(cx, &fx));
    wait(cx);
    // Long after the press that opened it.
    hover(cx, "up");
    wait(cx);
    assert!(menu_open(cx, &fx), "still open");
    assert!(!shown(cx), "none while a menu is up");
    keys(cx, &fx, "escape");

    // Pressed while it shows, then the pointer leaves before any tooltip is
    // due anywhere, and comes back later: the hold ended when it left,
    // whether or not GPUI built a tooltip on the way out.
    hover(cx, "sidebar");
    hover(cx, "up");
    wait(cx);
    assert!(shown(cx), "the Up button's tooltip again");
    with_window(cx, &fx, |w, cx| w.click("up", cx));
    settle(cx, &fx);
    hover(cx, "sidebar");
    wait(cx);
    hover(cx, "up");
    wait(cx);
    assert!(shown(cx), "back after leaving, no tooltip built in between");

    // Pressed, then the pointer leaves the window from the target (no move
    // off it inside the window) and comes back onto it: shown.
    with_window(cx, &fx, |w, cx| w.click("up", cx));
    settle(cx, &fx);
    let up = found(cx, &fx, "up").expect("Up");
    with_window(cx, &fx, |w, cx| {
        use gpui_kit::InputEvent as _;
        w.dispatch_event(
            gpui_kit::MouseExitEvent {
                position: up.center(),
                pressed_button: None,
                modifiers: gpui_kit::Modifiers::default(),
            }
            .to_platform_input(),
            cx,
        );
    });
    settle(cx, &fx);
    hover(cx, "up");
    wait(cx);
    assert!(shown(cx), "back after leaving the window");
}

/// KIT-B-R11 review: a press holds the target it lands on, not one drawn
/// under whatever took it: a press on the Settings overlay over the Up
/// button leaves Up's tooltip free once the overlay is gone.
#[gpui_kit::test]
fn a_press_on_what_covers_a_target_does_not_hold_it(cx: &mut TestAppContext) {
    use gpui_kit::InputEvent as _;
    let fx = fixture(cx);
    let at = found(cx, &fx, "up").expect("Up").center();
    let before = path(cx, &fx);
    run(cx, &fx, CommandId::OpenSettings);
    let event = |down: bool| {
        if down {
            gpui_kit::MouseDownEvent {
                button: gpui_kit::MouseButton::Left,
                position: at,
                modifiers: gpui_kit::Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input()
        } else {
            gpui_kit::MouseUpEvent {
                button: gpui_kit::MouseButton::Left,
                position: at,
                modifiers: gpui_kit::Modifiers::default(),
                click_count: 1,
            }
            .to_platform_input()
        }
    };
    with_window(cx, &fx, |w, cx| {
        w.dispatch_event(
            gpui_kit::MouseMoveEvent {
                position: at,
                pressed_button: None,
                modifiers: gpui_kit::Modifiers::default(),
            }
            .to_platform_input(),
            cx,
        );
        w.dispatch_event(event(true), cx);
        w.dispatch_event(event(false), cx);
    });
    settle(cx, &fx);
    assert_eq!(path(cx, &fx), before, "the press did not reach Up");
    if found(cx, &fx, "settings-body").is_some() {
        keys(cx, &fx, "escape");
    }
    with_window(cx, &fx, |w, cx| w.hover("up", cx));
    settle(cx, &fx);
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx, &fx);
    assert!(found(cx, &fx, "tooltip").is_some(), "Up's tooltip");
}

/// KIT-B-R11 review: while a menu is open only targets outside it are
/// held back; the menu's own rows keep theirs. `ContextMenu.svelte:477`
/// titles a disabled Open with… with its reason, and the WebView's menu is
/// HTML (no GTK grab), so WebKitGTK shows that title over the open menu.
#[gpui_kit::test]
fn an_open_menus_own_rows_keep_their_tooltips(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let shown = |cx: &mut TestAppContext| texts_in(cx, &fx, "tooltip-label");
    let wait = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_millis(600));
        settle(cx, &fx);
    };
    // A folder's menu starts with a disabled Open with…, its reason titled.
    let alpha = format!("entry-{}", s(&fx.root.join("alpha")));
    with_window(cx, &fx, |w, cx| w.right_click(alpha, cx));
    settle(cx, &fx);
    assert!(menu_open(cx, &fx));
    with_window(cx, &fx, |w, cx| w.within("popup-menu").hover(0usize, cx));
    settle(cx, &fx);
    wait(cx);
    let reason = shown(cx);
    assert!(
        reason.iter().any(|t| !t.is_empty()),
        "the disabled row's reason shows over its own menu: {reason:?}"
    );
    // A target outside the menu still shows none.
    with_window(cx, &fx, |w, cx| w.hover("up", cx));
    settle(cx, &fx);
    wait(cx);
    assert!(menu_open(cx, &fx), "still open");
    assert!(shown(cx).is_empty(), "none from outside the menu");
    keys(cx, &fx, "escape");
}

/// KIT-B-R11 review: a press holds the element pressed, not every element
/// whose tooltip reads the same. Two tabs on one folder share their title
/// (its path); pressing one and moving to the other shows the other's, and
/// an element inside the pressed one keeps its own.
#[gpui_kit::test]
fn a_press_holds_its_target_not_every_target_with_its_text(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    run(cx, &fx, CommandId::NewTab);
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane()
            .update(cx, |p, cx| p.navigate(&s(&fx.root), cx))
    });
    settle(cx, &fx);
    let shown = |cx: &mut TestAppContext| texts_in(cx, &fx, "tooltip-label");
    let wait = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_millis(600));
        settle(cx, &fx);
    };
    with_window(cx, &fx, |w, cx| w.hover(("tab", 0usize), cx));
    settle(cx, &fx);
    wait(cx);
    let first = shown(cx);
    assert!(!first.is_empty(), "the first tab's title");
    with_window(cx, &fx, |w, cx| w.click(("tab", 0usize), cx));
    settle(cx, &fx);
    with_window(cx, &fx, |w, cx| w.hover(("tab", 1usize), cx));
    settle(cx, &fx);
    wait(cx);
    assert_eq!(shown(cx), first, "the other tab, same text, shows its own");

    // A target inside the pressed one is another target: pressed on its
    // title, the active tab holds its own tooltip, not its Close button's.
    with_window(cx, &fx, |w, cx| w.click(("tab", 1usize), cx));
    settle(cx, &fx);
    with_window(cx, &fx, |w, cx| w.hover(("tab-close", 1usize), cx));
    settle(cx, &fx);
    wait(cx);
    assert_eq!(
        shown(cx),
        ["Close"],
        "the Close button inside the pressed tab"
    );
}

/// KIT-B-R11 review: the Go back pill pressed by Enter takes the folder
/// away and the keyboard to the list. In the WebView focus drops to the
/// body with the pill, and the held key's auto-repeats go nowhere; here
/// they reached the list and opened the cursor row (the folder just left).
/// A fresh Enter after the release is the list's again.
#[gpui_kit::test]
fn a_held_enter_that_pressed_go_back_opens_nothing_on_the_list(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let empty = fx.root.join("empty");
    fs::create_dir(&empty).unwrap();
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane()
            .update(cx, |p, cx| p.navigate(&s(&empty), cx))
    });
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| w.click("empty-state", cx))
        .unwrap();
    settle(cx, &fx);
    keys(cx, &fx, "shift-tab");
    let enter = |cx: &mut TestAppContext, down: bool, held: bool| {
        let keystroke = gpui_kit::Keystroke::parse("enter").unwrap();
        with_window(cx, &fx, |w, cx| {
            let event = if down {
                gpui_kit::InputEvent::to_platform_input(gpui_kit::KeyDownEvent {
                    keystroke,
                    is_held: held,
                    prefer_character_input: false,
                })
            } else {
                gpui_kit::InputEvent::to_platform_input(gpui_kit::KeyUpEvent { keystroke })
            };
            w.dispatch_event(event, cx);
        });
        settle(cx, &fx);
    };
    enter(cx, true, false);
    assert_eq!(path(cx, &fx), s(&fx.root), "Enter on the pill goes back");
    for _ in 0..3 {
        enter(cx, true, true);
    }
    assert_eq!(
        path(cx, &fx),
        s(&fx.root),
        "the held Enter's repeats open nothing"
    );
    // Released, the next Enter (no other key between) is the list's: it
    // opens the cursor row.
    enter(cx, false, false);
    enter(cx, true, false);
    assert_ne!(path(cx, &fx), s(&fx.root), "a fresh Enter opens the row");

    // Another key ends an auto-repeat, and a window that loses focus gets
    // no key-up: either way the next Enter is the list's again.
    let press_pill = |cx: &mut TestAppContext| {
        for dir in [&fx.root, &empty] {
            fx.ws.update(cx, |ws, cx| {
                ws.active_pane().update(cx, |p, cx| p.navigate(&s(dir), cx))
            });
            settle(cx, &fx);
        }
        cx.update_window(fx.handle, |_, w, cx| w.click("empty-state", cx))
            .unwrap();
        settle(cx, &fx);
        keys(cx, &fx, "shift-tab");
        enter(cx, true, false);
        assert_eq!(path(cx, &fx), s(&fx.root));
        enter(cx, true, true);
        assert_eq!(path(cx, &fx), s(&fx.root), "a repeat");
    };
    press_pill(cx);
    keys(cx, &fx, "down");
    enter(cx, true, false);
    assert_ne!(path(cx, &fx), s(&fx.root), "Enter after another key");
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    press_pill(cx);
    gpui_kit::VisualTestContext::from_window(fx.handle, cx).deactivate_window();
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    settle(cx, &fx);
    enter(cx, true, false);
    assert_ne!(
        path(cx, &fx),
        s(&fx.root),
        "Enter after the window came back"
    );
}

/// The popup menu's rows as a layout surface: rows inside its 4px padding
/// and 1px edge, their check, icon and label parts inside each row.
fn menu_surface(cx: &mut TestAppContext, fx: &Fixture, inset: f32) -> common::layout::Surface {
    use common::layout::{self, Axis, Rect, Role};
    with_window(cx, fx, |w, _| {
        let menu = Rect::of(w.find("popup-menu").bounds());
        let content = Rect::new(
            menu.x0 + inset,
            menu.y0 + inset,
            menu.x1 - inset,
            menu.y1 - inset,
        );
        layout::collect(w, "popup menu", &["popup-menu"], content, Axis::Y, |id| {
            if id.parse::<usize>().is_ok() {
                Some(Role::Item)
            } else if id.starts_with("menu-") {
                Some(Role::Part)
            } else {
                None
            }
        })
    })
}

/// KIT-5: the sidebar's section and row menus hold the layout invariants
/// at 100% and 150%, at the pointer and against the window's bottom edge.
#[gpui_kit::test]
fn the_sidebar_menus_hold_the_layout_invariants(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("beta/doc.txt"), "x").unwrap();
    select(cx, &fx, "b");
    keys(cx, &fx, "enter");
    select(cx, &fx, "d");
    keys(cx, &fx, "enter");
    assert_eq!(sidebar_recent(cx), ["beta"]);
    for zoom in [100u32, 150] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        settle(cx, &fx);
        let scale = zoom as f32 / 100.;
        for target in [
            "side-header-Bookmarks",
            "side-header-Recent",
            "side-Bookmarks-0",
        ] {
            with_window(cx, &fx, |w, cx| w.right_click(target, cx));
            settle(cx, &fx);
            assert!(menu_open(cx, &fx), "{target} at {zoom}% opens its menu");
            let context = format!("{target} at {zoom}%");
            let surface = menu_surface(cx, &fx, (5. * scale).floor());
            assert!(
                surface
                    .nodes
                    .iter()
                    .any(|n| n.role == common::layout::Role::Item),
                "{context}: rows are observed"
            );
            common::layout::assert_clean(&surface, &context);
            let (menu, window) = with_window(cx, &fx, |w, _| {
                (w.find("popup-menu").bounds(), w.viewport_size())
            });
            assert!(
                menu.bottom() <= window.height && menu.right() <= window.width,
                "{context}: inside the window: {menu:?}"
            );
            press(cx, &fx, "escape");
            assert!(!menu_open(cx, &fx));
        }
    }
}

/// `windows-fixes.spec.ts` "Context menu in empty folder": a right-click on
/// the empty folder's placeholder still opens the folder's menu, with New
/// folder in it, and New folder creates one there.
#[gpui_kit::test]
fn right_clicking_an_empty_folders_placeholder_opens_its_menu(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let empty = fx.root.join("alpha");
    fx.ws
        .update(cx, |ws, cx| ws.navigate_active(&s(&empty), cx));
    settle(cx, &fx);
    assert!(with_window(cx, &fx, |w, _| w
        .try_find("empty-state")
        .is_some()));
    with_window(cx, &fx, |w, cx| w.right_click("empty-state", cx));
    settle(cx, &fx);
    let labels = texts_in(cx, &fx, "popup-menu");
    assert!(
        labels.contains(&"New folder".to_string()),
        "the folder's menu offers New folder: {labels:?}"
    );
    // Paste, ─, New folder (items count separators).
    with_window(cx, &fx, |w, cx| w.within("popup-menu").click(2usize, cx));
    settle(cx, &fx);
    press(cx, &fx, "enter");
    assert!(
        empty.join("New folder").is_dir(),
        "the menu acts on the empty folder"
    );
}

fn removable(root: Option<&Path>) -> explorer_platform::files::drives::Drive {
    explorer_platform::files::drives::Drive {
        name: "USB".into(),
        path: root.map(s),
        device_id: Some("/org/freedesktop/UDisks2/block_devices/sdb1".into()),
        kind: explorer_platform::files::drives::DriveKind::Removable,
        detail: None,
        provider: None,
    }
}

fn set_drives(cx: &mut TestAppContext, drives: Vec<explorer_platform::files::drives::Drive>) {
    cx.update(|cx| {
        cx.global_mut::<AppState>().drives = drives;
        cx.refresh_windows();
    });
}

/// PX-H9 (`FilesSidebarView.svelte:703-716`): `.drive-name` is `flex: 1;
/// min-width: 0` with an ellipsis and `.drive-detail` `flex-shrink: 0`, so
/// a long drive name gives way to "Not mounted", which stays whole inside
/// the row (parity run 2026-12-09-222847: the WebView's "PROMETHE…").
#[gpui_kit::test]
fn a_long_drive_name_gives_way_to_its_not_mounted_label(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let name = "PROMETHEUS EXTERNAL BACKUP VOLUME 2026";
    let mut drive = removable(None);
    drive.name = name.into();
    set_drives(cx, vec![drive]);
    settle(cx, &fx);
    let sidebar = find_bounds(cx, &fx, "sidebar");
    let painted = |cx: &mut TestAppContext, text: &str| {
        with_window(cx, &fx, |w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|t| t.visible() && t.text() == text)
                .map(|t| t.bounds())
        })
        .unwrap_or_else(|| panic!("{text:?} painted"))
    };
    let (label, detail) = (painted(cx, name), painted(cx, "Not mounted"));
    let row = with_window(cx, &fx, |w, _| {
        w.try_find("side-Drives-0")
            .or_else(|| w.try_find("side-Removable-0"))
            .map(|e| e.bounds())
    });
    assert!(
        detail.right() <= sidebar.right() - px(4.) + px(0.5),
        "the label stays inside the sidebar: {detail:?} in {sidebar:?} (row {row:?})"
    );
    assert!(
        label.right() <= detail.left() + px(0.5),
        "the name ends before the label: {label:?} / {detail:?}"
    );
}

/// `windows-fixes.spec.ts` "Removable drive removed": ejecting the drive a
/// pane sits on (in a subfolder of it, too) shows "Removable drive removed"
/// in place of the listing; remounting it lists the folder again, and Go
/// back leaves it. A fixed drive's folder is never "removed".
#[gpui_kit::test]
fn ejecting_the_drive_a_pane_sits_on_shows_the_drive_gone_state(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let usb = fx.root.join("alpha");
    fs::create_dir(usb.join("photos")).unwrap();
    fs::write(usb.join("photos/a.jpg"), "x").unwrap();
    set_drives(cx, vec![removable(Some(&usb))]);
    let photos = usb.join("photos");
    fx.ws
        .update(cx, |ws, cx| ws.navigate_active(&s(&photos), cx));
    settle(cx, &fx);
    let gone = |cx: &mut TestAppContext| {
        with_window(cx, &fx, |w, _| w.try_find("drive-gone-state").is_some())
    };
    let row = entry_id(&photos.join("a.jpg"));
    assert!(!gone(cx));
    assert!(with_window(cx, &fx, |w, _| w
        .try_find(row.clone())
        .is_some()));
    // Ejected: the volume stays known without a mount root.
    set_drives(cx, vec![removable(None)]);
    settle(cx, &fx);
    assert!(gone(cx), "the drive-gone state shows");
    let shown = texts_in(cx, &fx, "drive-gone-state");
    assert!(
        shown.contains(&"Removable drive removed".to_string())
            && shown
                .iter()
                .any(|t| t.starts_with("This drive was removed or ejected")),
        "{shown:?}"
    );
    assert!(
        with_window(cx, &fx, |w, _| w.try_find(row.clone()).is_none()),
        "the rows give way to the state"
    );
    let surface = with_window(cx, &fx, |w, _| {
        let area = common::layout::Rect::of(w.find("drive-gone-state").bounds());
        common::layout::collect(
            w,
            "drive gone",
            &["drive-gone-state"],
            area,
            common::layout::Axis::Y,
            |id| match id {
                "drive-gone-glyph" | "go-back" => Some(common::layout::Role::Item),
                _ => None,
            },
        )
    });
    common::layout::assert_clean(&surface, "drive-gone state");
    // Unplugged entirely, then back: the listing returns.
    set_drives(cx, Vec::new());
    settle(cx, &fx);
    assert!(gone(cx), "still gone with the volume unlisted");
    set_drives(cx, vec![removable(Some(&usb))]);
    settle(cx, &fx);
    assert!(!gone(cx), "remounted");
    assert!(with_window(cx, &fx, |w, _| w
        .try_find(row.clone())
        .is_some()));
    // Gone again; Go back leaves the drive for the folder before it.
    set_drives(cx, Vec::new());
    settle(cx, &fx);
    with_window(cx, &fx, |w, cx| w.click("go-back", cx));
    settle(cx, &fx);
    assert_eq!(path(cx, &fx), s(&fx.root));
    assert!(!gone(cx), "left the drive");
    // A folder never seen on a removable drive is a listing, not a removal.
    fx.ws
        .update(cx, |ws, cx| ws.navigate_active(&s(&photos), cx));
    settle(cx, &fx);
    assert!(!gone(cx), "no remembered drive, nothing removed");
}

/// `navigation-hover-feedback.spec.ts`: from a folder two levels under
/// home, the Home anchor at the start of the breadcrumbs goes to the home
/// folder, whose listing shows the folder it came through; focus is back in
/// the list. (Hover feedback settling at once holds by construction: GPUI's
/// `.hover` styles have no transition.)
#[gpui_kit::test]
fn the_home_anchor_goes_to_the_home_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let inner = fx.root.join("alpha/inner");
    fs::create_dir(&inner).unwrap();
    fx.ws
        .update(cx, |ws, cx| ws.navigate_active(&s(&inner), cx));
    settle(cx, &fx);
    assert_eq!(path(cx, &fx), s(&inner));
    with_window(cx, &fx, |w, cx| w.click("crumb-anchor", cx));
    settle(cx, &fx);
    assert_eq!(path(cx, &fx), s(&fx.root), "home");
    let alpha = entry_id(&fx.root.join("alpha"));
    assert!(
        with_window(cx, &fx, |w, _| w.try_find(alpha.clone()).is_some()),
        "the home listing shows alpha"
    );
    // The keys go to the list again: type-ahead selects there.
    select(cx, &fx, "be");
    assert_eq!(selected(cx, &fx), ["beta"]);
    keys(cx, &fx, "ctrl-alt-left");
    assert_eq!(path(cx, &fx), s(&inner), "one history entry, Back returns");
}

/// Ctrl+T without letting the new tab's listing run, then exactly one frame
/// drawn, in the same window update as the key: the end of an update draws
/// the window again, so a frame drawn in a later update is the new tab's
/// second (USER-2, `a_new_tabs_first_frame_lays_its_entries_out_as_it_settles`).
fn new_tab_unsettled(cx: &mut TestAppContext, fx: &Fixture) {
    let key = gpui_kit::Keystroke::parse("ctrl-t").unwrap();
    with_window(cx, fx, |w, cx| {
        w.dispatch_keystroke(key, cx);
        w.render_frame(cx);
    });
}

/// `new-tab-selection.spec.ts` / `new-tab-preview.spec.ts` (#1729, A:077):
/// Ctrl+T on a folder seeds the new tab with the source's rows, so from its
/// first frame, before its own listing has landed, it draws the rows with
/// exactly the row the listing will pick selected and the preview on that
/// row, in every view; the landed listing changes neither. Run at the
/// user's real setup (Small tiles at 140% zoom, USER-2): the new tab's
/// first frame also lays every entry out where the settled frame does, so
/// no frame draws the grid at the placeholder list's size (the recording's
/// one-frame flash of tiles about 1.5x too wide).
#[gpui_kit::test]
fn ctrl_t_draws_the_rows_selection_and_preview_from_its_first_frame(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |s| {
        s.settings.zoom_level = 140.;
        s.settings.thumbnail_size = "small".into();
    });
    // Enough entries that the Tiles grid wraps (and stretches) at the
    // placeholder list's 800px width but not at the real one's.
    for i in 0..40 {
        fs::write(fx.root.join(format!("f{i:02}.txt")), "").unwrap();
    }
    keys(cx, &fx, "f5");
    let first = fx.root.join("alpha");
    let names = ["alpha", "beta", "f00.txt", "f01.txt"];
    let boxes = |cx: &mut TestAppContext| {
        with_window(cx, &fx, |w, _| {
            names
                .map(|n| w.try_find(entry_id(&fx.root.join(n))).map(|e| e.bounds()))
                .to_vec()
        })
    };
    // With the preview docked (its rows are the ones to assert) and
    // without it (the list is wide enough to differ from the placeholder).
    for preview in [true, false] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.show_preview_pane = preview));
        settle(cx, &fx);
        for view in [
            CommandId::ViewDetails,
            CommandId::ViewList,
            CommandId::ViewTiles,
        ] {
            run(cx, &fx, view);
            let before = tab_count(cx, &fx);
            assert_eq!(selected(cx, &fx), ["alpha"], "{view:?}: the listing's pick");
            new_tab_unsettled(cx, &fx);
            assert_eq!(tab_count(cx, &fx), before + 1, "{view:?}: the tab opened");
            let frame = |cx: &mut TestAppContext, when: &str| {
                assert_eq!(
                    selected(cx, &fx),
                    ["alpha"],
                    "{view:?} {when}: one row selected"
                );
                assert!(
                    with_window(cx, &fx, |w, _| w.try_find(entry_id(&first)).is_some()),
                    "{view:?} {when}: the rows are drawn"
                );
                if !preview {
                    return;
                }
                let shown = fx.ws.read_with(cx, |ws, cx| {
                    ws.preview().read(cx).subject().map(|s| s.path.clone())
                });
                assert_eq!(
                    shown,
                    Some(s(&first)),
                    "{view:?} {when}: the preview stays on the row"
                );
                assert!(
                    with_window(cx, &fx, |w, _| w.try_find("preview-filename").is_some()),
                    "{view:?} {when}: its header is drawn"
                );
            };
            frame(cx, "first frame");
            let first_boxes = boxes(cx);
            assert!(
                first_boxes.iter().all(Option::is_some),
                "{view:?}: every entry is drawn in the first frame"
            );
            settle(cx, &fx);
            frame(cx, "settled");
            assert_eq!(
                first_boxes,
                boxes(cx),
                "{view:?} (preview {preview}): the first frame's entries are where the settled frame puts them"
            );
        }
    }
}

/// `new-tab-selection.spec.ts` "a click before the new tab's listing
/// settles keeps the clicked row".
#[gpui_kit::test]
fn a_click_before_the_new_tabs_listing_lands_keeps_its_row(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    new_tab_unsettled(cx, &fx);
    let notes = entry_id(&fx.root.join("notes.txt"));
    with_window(cx, &fx, |w, cx| w.click(notes.clone(), cx));
    with_window(cx, &fx, |w, cx| w.render_frame(cx));
    assert_eq!(selected(cx, &fx), ["notes.txt"]);
    settle(cx, &fx);
    assert_eq!(
        selected(cx, &fx),
        ["notes.txt"],
        "the landed listing keeps it"
    );
}

/// L:1703 (`1703-pane-continuity`): right after a split, a command picked in
/// the palette acts on the new pane, the one that has focus, and leaves the
/// source pane as it was; the keys go back to the new pane after it.
#[gpui_kit::test]
fn a_palette_command_after_a_split_acts_on_the_new_pane(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let source = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    run(cx, &fx, CommandId::SplitRight);
    let split = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    assert_ne!(
        split.entity_id(),
        source.entity_id(),
        "the new pane is active"
    );
    keys(cx, &fx, "ctrl-shift-p");
    type_text(cx, &fx, "List View");
    press(cx, &fx, "enter");
    assert_eq!(split.read_with(cx, |p, _| p.state.view), ViewMode::List);
    assert_eq!(
        source.read_with(cx, |p, _| p.state.view),
        ViewMode::Details,
        "the source pane is untouched"
    );
    assert_eq!(
        fx.ws.read_with(cx, |ws, _| ws.active_pane()).entity_id(),
        split.entity_id(),
        "still the active pane"
    );
    select(cx, &fx, "ze");
    assert_eq!(
        split.read_with(cx, |p, _| p
            .state
            .selected_entries()
            .into_iter()
            .map(|(p, _)| p)
            .collect::<Vec<_>>()),
        [s(&fx.root.join("zeta.md"))],
        "the keys are the new pane's"
    );
}

/// `breadcrumb-drop.spec.ts`, C:4ae846196 (A:115, C:33343e527): an entry
/// dragged onto an ancestor's breadcrumb moves into that folder, in every
/// view, even with the copy modifier held (a breadcrumb drop never copies);
/// the row leaves the listing and the move is reported.
#[gpui_kit::test]
fn dropping_an_entry_on_an_ancestor_breadcrumb_always_moves_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let inner = fx.root.join("alpha/inner");
    fs::create_dir(&inner).unwrap();
    for (i, view) in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("trip-{i}.txt");
        fs::write(inner.join(&name), "x").unwrap();
        fx.ws
            .update(cx, |ws, cx| ws.navigate_active(&s(&inner), cx));
        settle(cx, &fx);
        run(cx, &fx, view);
        // The crumbs after the home anchor: alpha, inner.
        assert!(with_window(cx, &fx, |w, _| w.try_find("crumb-1").is_some()));
        // Hold the copy modifier through the drag.
        let ctrl = gpui_kit::Modifiers {
            control: true,
            platform: cfg!(target_os = "macos"),
            alt: cfg!(target_os = "macos"),
            ..Default::default()
        };
        with_window(cx, &fx, |w, cx| {
            w.dispatch_event(
                gpui_kit::PlatformInput::ModifiersChanged(gpui_kit::ModifiersChangedEvent {
                    modifiers: ctrl,
                    capslock: Default::default(),
                }),
                cx,
            );
        });
        let row = entry_id(&inner.join(&name));
        with_window(cx, &fx, |w, cx| {
            let from = w.find(row.clone()).bounds().center();
            let to = w.find("crumb-0").bounds().center();
            w.drag(from, to, cx);
        });
        settle(cx, &fx);
        with_window(cx, &fx, |w, cx| {
            w.dispatch_event(
                gpui_kit::PlatformInput::ModifiersChanged(gpui_kit::ModifiersChangedEvent {
                    modifiers: Default::default(),
                    capslock: Default::default(),
                }),
                cx,
            );
        });
        assert!(
            fx.root.join("alpha").join(&name).exists(),
            "{view:?}: in alpha"
        );
        assert!(!inner.join(&name).exists(), "{view:?}: moved, not copied");
        assert!(
            with_window(cx, &fx, |w, _| w.try_find(row.clone()).is_none()),
            "{view:?}: the row left the listing"
        );
        assert!(
            toasts(cx, &fx).iter().any(|(_, t)| t.starts_with("Moved")),
            "{view:?}: {:?}",
            toasts(cx, &fx)
        );
    }
    // A folder is never moved into itself through its own crumb.
    fx.ws.update(cx, |ws, cx| {
        ws.navigate_active(&s(&fx.root.join("alpha")), cx)
    });
    settle(cx, &fx);
    run(cx, &fx, CommandId::ViewDetails);
    with_window(cx, &fx, |w, cx| {
        let from = w.find(entry_id(&inner)).bounds().center();
        let to = w.find("crumb-0").bounds().center();
        w.drag(from, to, cx);
    });
    settle(cx, &fx);
    assert!(inner.is_dir(), "inner stays where it was");
}

/// TXT-R3: each bare input's placeholder takes its class's
/// `::placeholder` colour, not the kit's muted (secondary) text: Quick
/// Open, the Command Palette, the option picker, Settings', Keyboard
/// Shortcuts' and Search in Files' query and result filter in
/// `--text-tertiary` (`QuickOpen.svelte:425-427`,
/// `CommandPalette.svelte:290-292`, `OptionPicker.svelte:180-182`,
/// `SettingsDialog.svelte:626-628`, `KeybindingsSettings.svelte:375-377`,
/// `ContentSearchDialog.svelte:440-442`, `:516-518`); the Plugins search
/// (`.plugins-search`) and the theme picker (`.search-input`,
/// `ThemePicker.svelte:264-272`) set none, so WebKit's `darkGray`; in a
/// light and a dark theme. Quick Open and the palette show their prompt
/// through the input's own placeholder.
#[gpui_kit::test]
fn each_bare_inputs_placeholder_takes_its_css_colour(cx: &mut TestAppContext) {
    use explorer_gpui::ui::field::UA_PLACEHOLDER;
    use explorer_gpui::ui::theme::{hsla, Tokens};
    use explorer_gpui::ui::workspace::Overlay;
    use gpui_kit::component::input::InputState;
    let fx = fixture(cx);
    let colour = |cx: &mut TestAppContext, input: Entity<InputState>| {
        input.read_with(cx, |s, _| s.placeholder_paint_color())
    };
    for theme in ["light", "dark"] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.theme = theme.into()));
        settle(cx, &fx);
        let t = cx.update(|cx| Tokens::get(cx).t);
        assert_eq!(t.dark, theme == "dark", "the {theme} theme applied");
        let tertiary = hsla(t.text_tertiary);
        assert_ne!(tertiary, hsla(t.text_secondary));
        let ua = hsla(UA_PLACEHOLDER);
        let mut seen = Vec::new();
        let mut check = |what: &str, got: gpui_kit::Hsla, want: gpui_kit::Hsla| {
            assert_eq!(got, want, "{theme}: {what}");
            seen.push(what.to_string());
        };

        for (id, prompt) in [
            (CommandId::QuickOpen, "Search files..."),
            (CommandId::CommandPalette, "Type a command..."),
        ] {
            run(cx, &fx, id);
            let input = fx.ws.read_with(cx, |ws, cx| {
                ws.picker().expect("open").read(cx).prompt_input().clone()
            });
            let text = input.read_with(cx, |s, _| s.presentation().placeholder().to_string());
            assert_eq!(text, prompt, "{theme}: {id:?}'s prompt");
            check(&format!("{id:?}"), colour(cx, input), tertiary);
            keys(cx, &fx, "escape");
        }

        run(cx, &fx, CommandId::SetTileSize);
        let input = fx.ws.read_with(cx, |ws, cx| {
            ws.option_picker()
                .expect("open")
                .read(cx)
                .prompt_input()
                .clone()
        });
        check("option picker", colour(cx, input), tertiary);
        keys(cx, &fx, "escape");

        run(cx, &fx, CommandId::SwitchTheme);
        let input = fx.ws.read_with(cx, |ws, cx| {
            ws.theme_picker()
                .expect("open")
                .read(cx)
                .prompt_input()
                .clone()
        });
        check("theme picker", colour(cx, input), ua);
        keys(cx, &fx, "escape");

        run(cx, &fx, CommandId::OpenContentSearch);
        let (query, filter) = fx.ws.read_with(cx, |ws, cx| {
            let v = ws.content_search().expect("open").read(cx);
            (v.prompt_input().clone(), v.filter_input().clone())
        });
        check("content search", colour(cx, query), tertiary);
        check("content filter", colour(cx, filter), tertiary);
        keys(cx, &fx, "escape");

        for (id, ua_default) in [
            (CommandId::OpenSettings, false),
            (CommandId::OpenKeybindings, false),
            (CommandId::OpenPlugins, true),
        ] {
            run(cx, &fx, id);
            let input = fx.ws.read_with(cx, |ws, cx| match ws.overlay() {
                Some(Overlay::Settings(v)) => v.read(cx).prompt_input().clone(),
                Some(Overlay::Keybindings(v)) => v.read(cx).prompt_input().clone(),
                Some(Overlay::Plugins(v)) => v.read(cx).prompt_input().clone(),
                _ => panic!("{id:?} opened no dialog"),
            });
            check(
                &format!("{id:?}"),
                colour(cx, input),
                if ua_default { ua } else { tertiary },
            );
            keys(cx, &fx, "escape");
        }
        assert_eq!(seen.len(), 9, "{theme}: {seen:?}");
    }
}

/// `KIT-A-R5`: the focused filter pill's glow (`FilterBar.svelte:206-210`
/// `:focus-within`: `box-shadow: 0 0 0 2px <accent 15%>`) is a 2px ring
/// outside its border box, as CSS paints an outer shadow, and never under
/// the pill, whose `--control-fill-secondary` is translucent: GPUI drew
/// the shadow under the whole box, which tinted the focused pill a light
/// accent grey where the WebView's stays dark. Every quad painted inside
/// the pill is its own fill or edge, never the glow.
#[gpui_kit::test]
fn the_focused_filters_glow_rings_it_outside_and_never_tints_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-f");
    assert!(filter_open(cx, &fx));
    let t = cx.update(|cx| explorer_gpui::ui::theme::Tokens::get(cx).t);
    let glow = explorer_gpui::ui::theme::hsla(t.accent.mix_transparent(15.0));
    let pill = find_bounds(cx, &fx, "filter-bar");
    let mid = f32::from(pill.center().y);
    let outside = (f32::from(pill.left()) - 1., mid);
    assert!(
        top_colour(cx, &fx, outside).is_some_and(|c| common::paint::same(c, glow)),
        "the glow rings the pill 2px out: {:?}",
        top_colour(cx, &fx, outside)
    );
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    for x in [0.25f32, 0.5, 0.75] {
        let p = gpui_kit::point(f32::from(pill.left()) + f32::from(pill.size.width) * x, mid);
        for q in &quads {
            if let Some(common::paint::Paint::Solid(c)) = common::paint::paint_at(q, scale, p) {
                assert!(
                    !common::paint::same(c, glow),
                    "no glow under the pill at {p:?}"
                );
            }
        }
    }
}

fn filter_text(cx: &mut TestAppContext, fx: &Fixture) -> String {
    fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).state.filter().to_string()
    })
}

/// DEVSYNC-1 review: a chord prefix whose next key continues no binding
/// swallows that key (`window-keyboard.ts`: a pending chord's unmatched
/// key is `preventDefault`ed; `window-keys.ts`: a prefix the field yielded
/// owns the next key), in a text field and in the list (no type-ahead),
/// and the chord ends there. Only the rename box, an exclusive field, keeps
/// every key (`exclusiveField`: "pass").
#[gpui_kit::test]
fn an_unmatched_chord_suffix_is_swallowed_in_fields_and_the_list(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-f");
    type_text(cx, &fx, "aby");
    keys(cx, &fx, "ctrl-k");
    keys(cx, &fx, "x");
    assert_eq!(filter_text(cx, &fx), "aby", "Ctrl+K, then X");
    keys(cx, &fx, "ctrl-k x");
    assert_eq!(filter_text(cx, &fx), "aby", "Ctrl+K X in one go");
    keys(cx, &fx, "y");
    assert_eq!(
        filter_text(cx, &fx),
        "abyy",
        "the chord ended: typing again"
    );
    press(cx, &fx, "escape");
    assert_eq!(names(cx, &fx).len(), 4, "the filter closed");

    select(cx, &fx, "a");
    assert_eq!(selected(cx, &fx), ["alpha"]);
    for prefix in ["ctrl-k", "alt-m"] {
        cx.executor().advance_clock(Duration::from_secs(1));
        keys(cx, &fx, prefix);
        keys(cx, &fx, "z");
        assert_eq!(
            selected(cx, &fx),
            ["alpha"],
            "{prefix}, then Z: no type-ahead"
        );
    }
    select(cx, &fx, "z");
    assert_eq!(
        selected(cx, &fx),
        ["zeta.md"],
        "type-ahead works after the chord"
    );

    // The rename box keeps the key.
    select(cx, &fx, "n");
    keys(cx, &fx, "f2");
    type_text(cx, &fx, "ren");
    keys(cx, &fx, "ctrl-k");
    keys(cx, &fx, "x");
    press(cx, &fx, "enter");
    assert!(fx.root.join("renx.txt").exists(), "{:?}", names(cx, &fx));
}

/// Batch FRAC review: at zooms where 13px's `normal` line is fractional
/// the address text line and its box are the same whole device pixels
/// WebKit snaps the line to (17px at 110%, 22 at 140%, 31 at 200%); the
/// unrounded line (17.32 at 110%) stood taller than its 17px box.
#[gpui_kit::test]
fn the_address_line_and_its_box_snap_to_one_whole_pixel_height(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for (zoom, want) in [(110f32, 17f32), (140., 22.), (200., 31.)] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        settle(cx, &fx);
        keys(cx, &fx, "ctrl-l");
        let (line, frame) = fx.ws.read_with(cx, |ws, cx| {
            (ws.address_line_height(cx), ws.address_box_height(cx))
        });
        let (line, frame) = (
            f32::from(line.expect("laid out")),
            f32::from(frame.expect("laid out")),
        );
        assert!(
            (line - want).abs() <= 0.01 && (frame - want).abs() <= 0.01,
            "{zoom}%: the line is {line}px in a {frame}px box, WebKit {want}"
        );
        keys(cx, &fx, "escape");
    }
}

/// `PX3-N6`: the address field is `.path-input`, 13px on an input's CSS
/// `normal` line (`BreadcrumbAutocomplete.svelte:179-190`): the selected
/// path's highlight is that line, 15.7px, 22px at 140% (the WebView's
/// y18-39), where GPUI's took the page's 1.5 line (28px, y14-41). The type
/// is 13px zoomed, 18.2px at 140%, not rounded to 18 (GPUI's path ran 4px
/// short of the WebView's, 369 vs 373px): the line is 1.2109 of it.
#[gpui_kit::test]
fn the_address_fields_selection_is_its_13px_normal_line(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let mut advance = Vec::new();
    // The `normal` line in whole device pixels: 16px at 100%, 22 at 140%.
    for (zoom, want) in [(100f32, 16f32), (140., 22.)] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        settle(cx, &fx);
        keys(cx, &fx, "ctrl-l");
        keys(cx, &fx, "end");
        let (line, caret) = fx.ws.read_with(cx, |ws, cx| {
            (ws.address_line_height(cx), ws.address_caret_x(cx))
        });
        let line = line.expect("the address field is laid out");
        assert!(
            (f32::from(line) - want).abs() <= 0.05,
            "{zoom}%: the selection is {line:?} tall, CSS {want}"
        );
        advance.push(f32::from(caret.expect("the caret")));
        keys(cx, &fx, "escape");
    }
    // The same path at 18.2px is 1.4 times its 13px advance (18px type
    // would make it 1.385).
    let ratio = advance[1] / advance[0];
    assert!(
        (ratio - 1.4).abs() <= 0.004,
        "the path's advance grows {ratio} from 100% to 140%: {advance:?}"
    );
}

/// PX5-N4 (`+page.svelte` `::selection { background: color-mix(in srgb,
/// var(--accent) 30%, transparent) }`): selected text in a field is
/// highlighted in the accent at 30%. Run 2026-12-14-041742 (address-edit,
/// aurora): the WebView's highlight #2d6260 over the field's #192a2f, the
/// shell's #2a5958 (25%).
#[gpui_kit::test]
fn a_fields_selection_is_the_accent_at_thirty_percent(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-l");
    // Every field's selection paints the kit's selection colour (the
    // address field's highlight is not a quad the test can read back).
    let (accent, selection) = cx.read(|cx| {
        (
            ui::theme::Tokens::get(cx).t.accent,
            gpui_kit::component::Theme::global(cx).colors.selection,
        )
    });
    let want = ui::theme::hsla(accent).opacity(0.3).to_rgb();
    let got = selection.to_rgb();
    assert!(
        (got.r - want.r).abs() < 0.01
            && (got.g - want.g).abs() < 0.01
            && (got.b - want.b).abs() < 0.01
            && (got.a - 0.3).abs() < 0.01,
        "the selection is the accent at 30%: {got:?}, want {want:?}"
    );
}

/// AUD-6b (`CaretPicker.svelte`: the backdrop renders while open, the card
/// only `{#if dirs.length > 0}`): a caret over a folder with no subfolders
/// opens with no card, and like any open picker its backdrop takes the next
/// press, so a press on another separator only closes it; Escape closes it.
#[gpui_kit::test]
fn a_caret_over_a_folder_without_subfolders_opens_with_no_card(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    let inner = alpha.join("inner");
    fs::create_dir(&inner).unwrap();
    fs::write(alpha.join("file.txt"), "").unwrap();
    fx.ws
        .update(cx, |ws, cx| ws.navigate_active(&s(&inner), cx));
    settle(cx, &fx);
    // A crumb's parent holds it, so the case is a folder whose subfolders
    // went after the bar was drawn (or one that cannot be read).
    fs::remove_dir(&inner).unwrap();
    let caret = |i: usize| ElementId::from(("crumb-caret", i));
    let click = |cx: &mut TestAppContext, id: ElementId| {
        with_window(cx, &fx, |w, cx| w.click(id, cx));
        settle(cx, &fx);
    };
    let card = |cx: &mut TestAppContext| {
        with_window(cx, &fx, |w, _| w.try_find("popup-menu").map(|m| m.bounds()))
    };

    // Crumbs alpha (0) and inner (1): the caret before `inner` lists alpha.
    click(cx, caret(1));
    let open = card(cx).expect("the picker opens");
    assert_eq!(open.size, size(px(0.), px(0.)), "no card: {open:?}");
    assert!(texts_in(cx, &fx, "popup-menu").is_empty());
    click(cx, caret(0));
    assert_eq!(
        card(cx),
        None,
        "a press on another separator only closes it"
    );

    click(cx, caret(1));
    assert!(card(cx).is_some());
    press(cx, &fx, "escape");
    assert_eq!(card(cx), None, "Escape closes it");
    // A folder with subfolders still shows its card.
    click(cx, caret(0));
    assert_eq!(texts_in(cx, &fx, "popup-menu"), ["alpha", "beta"]);
}

/// AUD-4 (`CaretPicker.svelte`, `NavigationBar.svelte` `.caret-btn`): a
/// breadcrumb separator lists exactly the child folders of the folder
/// before it, by name, 4px under the separator; a row opens that folder;
/// Escape and a press outside close it, and a press on a separator while
/// one is open only closes it (the WebView's backdrop takes that press).
#[gpui_kit::test]
fn a_breadcrumb_caret_lists_the_child_folders_and_a_row_opens_one(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let alpha = fx.root.join("alpha");
    for d in ["inner", "Zed", "b10", "b9"] {
        fs::create_dir(alpha.join(d)).unwrap();
    }
    fs::write(alpha.join("file.txt"), "").unwrap();
    let inner = s(&alpha.join("inner"));
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&inner, cx));
    settle(cx, &fx);
    let menu_open =
        |cx: &mut TestAppContext| with_window(cx, &fx, |w, _| w.try_find("popup-menu").is_some());
    let caret = |i: usize| ElementId::from(("crumb-caret", i));
    let click = |cx: &mut TestAppContext, id: ElementId| {
        with_window(cx, &fx, |w, cx| w.click(id, cx));
        settle(cx, &fx);
    };

    // Home is the root: crumbs alpha (0) and inner (1). The caret before
    // `inner` lists alpha's folders, not its file, in `list_directory`'s
    // `Intl.Collator` order (not numeric: b10 before b9).
    click(cx, caret(1));
    assert_eq!(
        texts_in(cx, &fx, "popup-menu"),
        ["b10", "b9", "inner", "Zed"]
    );
    let (sep, menu) = (
        find_bounds(cx, &fx, caret(1)),
        find_bounds(cx, &fx, "popup-menu"),
    );
    assert!(near(menu.left(), sep.left(), 0.5), "{menu:?} under {sep:?}");
    assert!(
        near(menu.top(), sep.bottom() + px(4.), 0.5),
        "{menu:?} under {sep:?}"
    );
    for i in 0..4usize {
        let row = with_window(cx, &fx, |w, _| w.within("popup-menu").find(i).bounds());
        assert!(
            near(row.size.width, menu.size.width - px(10.), 1.0),
            "row {i} spans the menu: {row:?} in {menu:?}"
        );
    }
    press(cx, &fx, "escape");
    assert!(!menu_open(cx), "Escape closes it");

    // The first caret lists the anchor's (home's) folders.
    click(cx, caret(0));
    assert_eq!(texts_in(cx, &fx, "popup-menu"), ["alpha", "beta"]);
    // A press on a separator while it is open only closes it.
    click(cx, caret(0));
    assert!(!menu_open(cx), "a press on its separator closes it");
    click(cx, caret(0));
    click(cx, caret(1));
    assert!(
        !menu_open(cx),
        "a press on another separator only closes it"
    );
    click(cx, caret(0));
    click(cx, ElementId::from("status-bar"));
    assert!(!menu_open(cx), "a press outside closes it");

    click(cx, caret(1));
    with_window(cx, &fx, |w, cx| w.within("popup-menu").click(3usize, cx));
    settle(cx, &fx);
    assert!(!menu_open(cx));
    assert_eq!(
        pane(cx, &fx, |p| p.path().to_string()),
        s(&alpha.join("Zed"))
    );

    // Under zoom the card and its 4px gap scale with the UI.
    cx.update(|cx| AppState::update_settings(cx, |st| st.zoom_level = 140.));
    settle(cx, &fx);
    click(cx, caret(0));
    let (sep, menu) = (
        find_bounds(cx, &fx, caret(0)),
        find_bounds(cx, &fx, "popup-menu"),
    );
    assert!(
        near(menu.top(), sep.bottom() + px(4. * 1.4), 0.5),
        "{menu:?} under {sep:?}"
    );
    assert!(
        menu.size.width >= px(180. * 1.4 - 0.5),
        "min-width scales: {menu:?}"
    );
}

/// After `ms` more of the clock, the most opaque fill painted over `id`'s
/// own box (an element's opacity scales its fill's alpha).
fn fill_alpha(cx: &mut TestAppContext, fx: &Fixture, id: &'static str, ms: u64) -> f32 {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(ms));
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        let own = w.find(id).bounds();
        let scale = w.scale_factor();
        w.painted_quads()
            .into_iter()
            .filter(|q| {
                let b = q.bounds;
                (b.origin.x.0 / scale - f32::from(own.origin.x)).abs() < 0.5
                    && (b.origin.y.0 / scale - f32::from(own.origin.y)).abs() < 0.5
                    && (b.size.width.0 / scale - f32::from(own.size.width)).abs() < 0.5
            })
            .filter_map(|q| q.background.as_solid())
            .map(|c| c.a)
            .fold(0., f32::max)
    })
    .unwrap()
}

/// AUD-7 (`FileList.svelte:758-768`, `fadeIn`): the empty state fades in
/// over 300 ms; under reduced motion it is whole at once.
#[gpui_kit::test]
fn the_empty_state_fades_in(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let empty = fx.root.join("beta").join("void");
    fs::create_dir(&empty).unwrap();
    let typed = s(&empty);
    cx.update(|cx| cx.set_reduce_motion(false));
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |p, cx| p.navigate(&typed, cx))
    });
    settle(cx, &fx);
    let first = fill_alpha(cx, &fx, "go-back", 0);
    let mid = fill_alpha(cx, &fx, "go-back", 30);
    let whole = fill_alpha(cx, &fx, "go-back", 400);
    assert!(whole > 0.1, "{whole}");
    assert!(first < 0.01, "it starts unseen: {first}");
    assert!(mid > first && mid < whole, "{first} {mid} {whole}");
    run(cx, &fx, CommandId::GoBack);
    settle(cx, &fx);
    cx.update(|cx| cx.set_reduce_motion(true));
    run(cx, &fx, CommandId::GoForward);
    settle(cx, &fx);
    assert_eq!(
        fill_alpha(cx, &fx, "go-back", 0),
        whole,
        "reduced motion: whole at once"
    );
}

/// The turn, in degrees, of the one-colour sprites (`svg()` glyphs) painted
/// inside `id` this frame, after moving the clock on `ms`.
fn sprite_turns(cx: &mut TestAppContext, fx: &Fixture, id: &'static str, ms: u64) -> Vec<f32> {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(ms));
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        let own = w.find(id).bounds();
        let scale = w.scale_factor();
        w.painted_monochrome_sprites()
            .into_iter()
            .filter(|s| {
                let c = s.bounds.center();
                own.contains(&gpui_kit::point(px(c.x.0 / scale), px(c.y.0 / scale)))
            })
            .map(|s| {
                let m = s.transformation.rotation_scale;
                m[1][0].atan2(m[0][0]).to_degrees()
            })
            .collect()
    })
    .unwrap()
}

/// AUD-7b (`FilesSidebarView.svelte:639-646`): a section header's chevron
/// points down while open and turns to point right over 80ms
/// (`--transition-fast`) as the section folds; it does not turn when first
/// drawn, and under reduced motion it turns at once.
#[gpui_kit::test]
fn a_section_chevron_turns_as_its_section_folds(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| cx.set_reduce_motion(false));
    let header = "side-header-Bookmarks";
    let open = sprite_turns(cx, &fx, header, 0);
    assert_eq!(open.len(), 1, "one chevron: {open:?}");
    assert!((open[0] - 90.).abs() < 0.5, "open points down: {open:?}");
    with_window(cx, &fx, |w, cx| w.click(header, cx));
    let start = sprite_turns(cx, &fx, header, 0)[0];
    let mid = sprite_turns(cx, &fx, header, 40)[0];
    let end = sprite_turns(cx, &fx, header, 200)[0];
    assert!(
        (start - 90.).abs() < 0.5,
        "it starts where it stood: {start}"
    );
    assert!(mid > 3. && mid < 45., "on its way, eased: {mid}");
    assert!(end.abs() < 0.5, "folded points right: {end}");
    cx.update(|cx| cx.set_reduce_motion(true));
    with_window(cx, &fx, |w, cx| w.click(header, cx));
    let snapped = sprite_turns(cx, &fx, header, 0)[0];
    assert!(
        (snapped - 90.).abs() < 0.5,
        "reduced motion: at once: {snapped}"
    );
}

/// AUD-7 (`FilterBar.svelte:139,158`, `filterIn`): Ctrl+F's pill fades in
/// over 150 ms.
#[gpui_kit::test]
fn the_filter_bar_fades_in(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| cx.set_reduce_motion(false));
    keys(cx, &fx, "ctrl-f");
    assert!(filter_open(cx, &fx));
    let first = fill_alpha(cx, &fx, "filter-bar", 0);
    let mid = fill_alpha(cx, &fx, "filter-bar", 20);
    let whole = fill_alpha(cx, &fx, "filter-bar", 300);
    assert!(whole > 0.01, "{whole}");
    assert!(first < whole * 0.05, "it starts unseen: {first} of {whole}");
    assert!(mid > first && mid < whole, "{first} {mid} {whole}");
}

/// The WebView keeps a hidden tab mounted (`.pane-tree.retained`,
/// `visibility: hidden`), so returning to a tab whose folder is empty
/// shows the empty state at once; its `fadeIn` ran when it first appeared
/// and does not replay.
#[gpui_kit::test]
fn returning_to_a_tab_does_not_refade_the_empty_state(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let empty = fx.root.join("beta").join("void");
    fs::create_dir(&empty).unwrap();
    let typed = s(&empty);
    cx.update(|cx| cx.set_reduce_motion(false));
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |p, cx| p.navigate(&typed, cx))
    });
    settle(cx, &fx);
    let whole = fill_alpha(cx, &fx, "go-back", 400);
    assert!(whole > 0.1, "{whole}");
    run(cx, &fx, CommandId::NewTab);
    settle(cx, &fx);
    run(cx, &fx, CommandId::PrevTab);
    settle(cx, &fx);
    let back = fill_alpha(cx, &fx, "go-back", 0);
    assert_eq!(
        back, whole,
        "tab switch replayed the fade: {back} of {whole}"
    );
}

/// The stop holding the keyboard, found by the focus ring it draws: the
/// ring's element (its id's debug form) and its region, named as
/// `keyboard-traversal.spec.ts` names them. `None`: no ring shows.
fn ringed_stop(cx: &mut TestAppContext, fx: &Fixture) -> Option<(String, &'static str)> {
    use gpui_kit::test::TestQueryExt as _;
    with_window(cx, fx, |w, _| {
        let rings: Vec<Vec<String>> = w
            .elements()
            .into_iter()
            .filter(|e| format!("{:?}", e.path().last()).contains("ring"))
            .map(|e| e.path().iter().map(|id| format!("{id:?}")).collect())
            .collect();
        assert!(rings.len() <= 1, "one ring at a time: {rings:?}");
        let path = rings.into_iter().next()?;
        let within = |id: &str| path.iter().any(|p| *p == format!("Name({id:?})"));
        let region = if within("title-bar") {
            "tabs"
        } else if within("sidebar-container") {
            "sidebar"
        } else if within("nav-bar") {
            "address-bar"
        } else if within("details-grid") {
            "file-list"
        } else if within("preview-dock") {
            "preview"
        } else if within("status-bar") {
            "status"
        } else if within("explorer-pane") {
            "pane"
        } else {
            "other"
        };
        Some((path[path.len() - 2].clone(), region))
    })
}

/// Presses `key` until the stop whose element's id (debug form) is `id`
/// draws its ring.
fn tab_to(cx: &mut TestAppContext, fx: &Fixture, key: &str, id: &str) -> bool {
    for _ in 0..80 {
        keys(cx, fx, key);
        if ringed_stop(cx, fx).is_some_and(|(at, _)| at == id) {
            return true;
        }
    }
    false
}

/// RN-7 / DV-TAB-1 (`keyboard-traversal.spec.ts`): Tab walks one cycle of
/// the window in the page's DOM order, every stop drawing its ring: the
/// title bar's tabs and buttons, the sidebar, the pane (its section stop,
/// its bar's buttons and breadcrumbs, each Details column's header button
/// before its separator, the list), then the preview's separator and its
/// content region; Shift+Tab walks the same cycle back.
#[gpui_kit::test]
fn tab_walks_the_windows_regions_in_the_pages_order(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, |s| s.settings.show_preview_pane = true);
    fs::write(fx.root.join("alpha/one.txt"), "one").unwrap();
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    assert_eq!(path(cx, &fx), s(&fx.root.join("alpha")));
    let mut cycle: Vec<(String, &'static str)> = Vec::new();
    for step in 0..120 {
        keys(cx, &fx, "tab");
        let stop = ringed_stop(cx, &fx).unwrap_or_else(|| panic!("step {step}: a ring shows"));
        if cycle.first() == Some(&stop) {
            break;
        }
        cycle.push(stop);
    }
    // Shift+Tab: the same stops, backwards (focus is on the first again).
    let walked = cycle.clone();
    let mut back = Vec::new();
    for _ in 1..walked.len() {
        keys(cx, &fx, "shift-tab");
        back.push(ringed_stop(cx, &fx).expect("a ring shows"));
    }
    let want: Vec<_> = walked[1..].iter().rev().cloned().collect();
    assert_eq!(back, want, "Shift+Tab walks the cycle back");
    // macOS keeps a lone tab in its native title bar: the cycle starts at
    // the sidebar there.
    let first = if cfg!(target_os = "macos") {
        "sidebar"
    } else {
        "tabs"
    };
    let start = cycle
        .iter()
        .position(|(_, r)| *r == first)
        .expect("the first region's stops");
    cycle.rotate_left(start);
    let mut runs: Vec<&str> = cycle.iter().map(|(_, r)| *r).collect();
    runs.dedup();
    let regions = [
        "tabs",
        "sidebar",
        "pane",
        "address-bar",
        "file-list",
        "preview",
    ];
    assert_eq!(runs, &regions[regions.len() - runs.len()..], "{cycle:?}");
    let order = |id: &str| {
        cycle
            .iter()
            .position(|(at, _)| at.contains(id))
            .unwrap_or_else(|| panic!("{id} is a stop: {cycle:?}"))
    };
    if !cfg!(target_os = "macos") {
        assert!(
            order("\"tab\"") < order(r#"Name("new-tab")"#),
            "the window tab, then New tab"
        );
    }
    assert!(
        order("\"up\"") < order(r#"Name("crumb-anchor")"#),
        "the buttons, then the crumbs"
    );
    assert!(order("crumb-anchor") < order("crumb-caret"));
    assert!(order("crumb-caret") < order("crumb-0"));
    assert!(
        order("col-Name") < order("resize-0"),
        "a header, then its separator"
    );
    assert!(order("resize-0") < order("col-Date modified"));
    assert!(order("preview-resize") < order("preview-content"));
}

/// The new stops press as the page's controls do: Enter on a crumb opens
/// its folder, on a Details header sorts by it, on a window tab activates
/// it; Space on New tab (a `<button>`) opens one on its release.
#[gpui_kit::test]
fn the_new_stops_take_enter_and_space(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("alpha/one.txt"), "one").unwrap();
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    assert!(
        tab_to(cx, &fx, "shift-tab", r#"Name("crumb-anchor")"#),
        "Shift+Tab reaches the anchor"
    );
    keys(cx, &fx, "enter");
    assert_eq!(path(cx, &fx), s(&fx.root), "Enter on the anchor opens home");
    assert!(
        tab_to(cx, &fx, "tab", r#"Name("col-Name")"#),
        "Tab reaches the Name header"
    );
    let before = names(cx, &fx);
    keys(cx, &fx, "enter");
    assert_ne!(
        names(cx, &fx),
        before,
        "Enter sorts by Name, descending now"
    );
    if cfg!(target_os = "macos") {
        return; // a lone tab is in the native title bar there: no New tab stop
    }
    assert!(
        tab_to(cx, &fx, "tab", r#"Name("new-tab")"#),
        "Tab reaches New tab"
    );
    let space = |cx: &mut TestAppContext, down: bool| {
        let keystroke = gpui_kit::Keystroke::parse("space").unwrap();
        with_window(cx, &fx, move |w, cx| {
            w.dispatch_event(
                if down {
                    gpui_kit::PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
                        keystroke,
                        is_held: false,
                        prefer_character_input: false,
                    })
                } else {
                    gpui_kit::PlatformInput::KeyUp(gpui_kit::KeyUpEvent { keystroke })
                },
                cx,
            );
        });
        settle(cx, &fx);
    };
    space(cx, true);
    assert_eq!(tab_count(cx, &fx), 1, "Space only arms the button");
    space(cx, false);
    assert_eq!(tab_count(cx, &fx), 2, "its release opens a tab");
    assert!(tab_to(cx, &fx, "shift-tab", r#"Name("new-tab")"#));
    assert!(
        tab_to(cx, &fx, "shift-tab", r#"NamedInteger("tab", 0)"#),
        "back to the first window tab"
    );
    keys(cx, &fx, "enter");
    assert_eq!(
        fx.ws.read_with(cx, |ws, _| ws.workspace().active_index()),
        0,
        "Enter activates it"
    );
    // F2 renames a split tab (`handleTabKeydown`, `canRenameTab`).
    keys(cx, &fx, "ctrl-shift-d");
    assert!(
        tab_to(cx, &fx, "shift-tab", r#"NamedInteger("tab", 0)"#),
        "back to the split tab"
    );
    keys(cx, &fx, "f2");
    assert!(
        found(cx, &fx, "tab-rename-input").is_some(),
        "F2 renames it"
    );
}

/// RN-7: the filter's input and its clear button (`FilterBar.svelte`, a
/// `<button>` once there is text) sit between the breadcrumbs and the
/// Details header in the Tab order; Enter on the clear button closes the
/// bar.
#[gpui_kit::test]
fn tab_walks_the_filter_and_its_clear_button(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    keys(cx, &fx, "ctrl-f");
    type_text(cx, &fx, "a");
    assert!(found(cx, &fx, "filter-bar").is_some());
    keys(cx, &fx, "tab");
    assert_eq!(
        ringed_stop(cx, &fx).map(|(at, _)| at),
        Some(r#"Name("filter-clear")"#.to_string()),
        "the input, then its clear button"
    );
    keys(cx, &fx, "tab");
    assert_eq!(
        ringed_stop(cx, &fx).map(|(at, _)| at),
        Some(r#"Name("col-Name")"#.to_string()),
        "then the Details header"
    );
    keys(cx, &fx, "shift-tab");
    keys(cx, &fx, "shift-tab");
    assert_eq!(ringed_stop(cx, &fx), None, "back in the input");
    keys(cx, &fx, "shift-tab");
    assert_eq!(
        ringed_stop(cx, &fx).map(|(at, _)| at),
        Some(r#"Name("crumb-anchor")"#.to_string()),
        "the breadcrumbs come before the filter"
    );
    assert!(tab_to(cx, &fx, "tab", r#"Name("filter-clear")"#));
    keys(cx, &fx, "enter");
    assert!(
        found(cx, &fx, "filter-bar").is_none(),
        "Enter closes the bar"
    );
}

/// RN-7: Enter or Space on a window tab activates it and the tab keeps the
/// keyboard (`WindowTabBar.svelte`'s `handleTabKeydown` only sets the
/// active tab; nothing focuses the new tab's list), its ring still drawn.
/// Enter on a crumb opens its folder and the list takes the keyboard
/// (`ExplorerPane.svelte`'s navigation focus request, accepted while the
/// crumb still has focus).
#[gpui_kit::test]
fn a_window_tab_keeps_the_keyboard_and_a_crumb_hands_it_to_the_list(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    keys(cx, &fx, "ctrl-t");
    let active =
        |cx: &mut TestAppContext| fx.ws.read_with(cx, |ws, _| ws.workspace().active_index());
    let on_list = |cx: &mut TestAppContext| {
        let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
        with_window(cx, &fx, |w, cx| {
            pane.read(cx).focus_handle_ref().is_focused(w)
        })
    };
    assert_eq!(active(cx), 1);
    let tab0 = r#"NamedInteger("tab", 0)"#;
    assert!(
        tab_to(cx, &fx, "shift-tab", tab0),
        "Shift+Tab reaches the first tab"
    );
    keys(cx, &fx, "enter");
    assert_eq!(active(cx), 0, "Enter activates it");
    assert_eq!(
        ringed_stop(cx, &fx).map(|(at, _)| at),
        Some(tab0.to_string()),
        "the tab keeps the keyboard and its ring"
    );
    assert!(!on_list(cx), "the list does not take the keyboard");
    keys(cx, &fx, "tab");
    let tab1 = r#"NamedInteger("tab", 1)"#;
    assert_eq!(
        ringed_stop(cx, &fx).map(|(at, _)| at),
        Some(tab1.to_string())
    );
    keys(cx, &fx, "space");
    assert_eq!(active(cx), 1, "Space activates it too");
    assert_eq!(
        ringed_stop(cx, &fx).map(|(at, _)| at),
        Some(tab1.to_string()),
        "and the tab keeps the keyboard"
    );
    select(cx, &fx, "a");
    keys(cx, &fx, "enter");
    assert!(
        tab_to(cx, &fx, "shift-tab", r#"Name("crumb-anchor")"#),
        "Shift+Tab reaches the anchor"
    );
    keys(cx, &fx, "enter");
    assert_eq!(path(cx, &fx), s(&fx.root), "Enter on the anchor opens home");
    assert!(on_list(cx), "the list takes the keyboard after a crumb");
}

/// KIT-C1-R4 review: only `ContextMenu.svelte`'s backdrop hands a right
/// press on to what is under it; `SidebarSectionMenu.svelte`'s only
/// closes, so a right press on a file row while the Bookmarks menu is open
/// closes it and opens no file menu.
#[gpui_kit::test]
fn a_right_press_outside_a_section_menu_only_closes_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    with_window(cx, &fx, |w, cx| w.right_click("side-header-Bookmarks", cx));
    settle(cx, &fx);
    assert!(menu_open(cx, &fx), "the section menu");
    let row = SharedString::from(format!("entry-{}", s(&fx.root.join("notes.txt"))));
    with_window(cx, &fx, |w, cx| w.right_click(row, cx));
    settle(cx, &fx);
    settle(cx, &fx);
    assert!(!menu_open(cx, &fx), "closed, and no file menu opened");
}

/// Each entry's painted top-left in pane `pane`, by element id, down from
/// the sidebar's top: where a split brings the tab strip in (macOS keeps a
/// lone tab in its native title bar), the whole window content shifts down
/// by it.
fn entry_places(
    cx: &mut TestAppContext,
    fx: &Fixture,
    pane: &str,
) -> std::collections::HashMap<String, (f32, f32)> {
    with_window(cx, fx, |w, _| {
        let top: f32 = w.find("sidebar".to_string()).bounds().origin.y.into();
        common::layout::observed(w, pane)
            .into_iter()
            .filter(|o| o.id().starts_with("entry-"))
            .map(|o| (o.id().to_string(), (o.rect.x0, o.rect.y0 - top)))
            .collect()
    })
}

/// RN-11, `pane-creation-motion.spec.ts` ("anchored reveal coordinates
/// live pane bounds and divider"): the source's frame is held over the new
/// pane and its edge moves back to its place over the split's 220ms, so the
/// new pane is uncovered from the divider's side: nothing of it shows on
/// the split's first frame, part way only what lies past the moving edge,
/// with the held frame drawn up to that edge, and all of it at the end.
#[gpui_kit::test]
fn a_split_uncovers_the_new_pane_from_the_dividers_side(cx: &mut TestAppContext) {
    // (split, along x, the new pane comes after the source)
    for (split, row, after) in [
        (CommandId::SplitRight, true, true),
        (CommandId::SplitLeft, true, false),
        (CommandId::SplitDown, false, true),
    ] {
        let fx = fixture(cx);
        for i in 0..40 {
            fs::write(fx.root.join(format!("file{i:02}.txt")), "x").unwrap();
        }
        fx.watcher.changed(&fx.root);
        cx.executor().advance_clock(Duration::from_secs(1));
        settle(cx, &fx);
        run(cx, &fx, CommandId::ViewTiles);
        cx.update(|cx| cx.set_reduce_motion(false));
        cx.dispatch_action(fx.handle, Run::keys(split));
        let mut frames = Vec::new();
        for ms in [0, 110, 130] {
            cx.executor().advance_clock(Duration::from_millis(ms));
            cx.run_until_parked();
            with_window(cx, &fx, |w, cx| w.render_frame(cx));
            frames.push(reveal_look(cx, &fx, row, after));
        }
        let ((lo, hi), first, held0) = &frames[0];
        assert!(
            first.is_empty(),
            "{split:?}: nothing of the new pane on the first frame: {first:?}"
        );
        assert!(
            held0.iter().any(|(a, b)| *a <= lo + 1.0 && *b >= hi - 1.0),
            "{split:?}: the held frame spans the new pane's room: {held0:?} over {lo}..{hi}"
        );
        let (_, mid, held) = &frames[1];
        // The held frame reaches part way into the new pane's room, and the
        // new pane shows only past its edge and the gap, on the far side.
        let edge = held
            .iter()
            .map(|(a, b)| if after { *b } else { *a })
            .find(|e| *e > lo + 10.0 && *e < hi - 10.0)
            .unwrap_or_else(|| {
                panic!("{split:?}: the held frame part way: {held:?} over {lo}..{hi}")
            });
        assert!(
            !mid.is_empty(),
            "{split:?}: part of the new pane shows part way"
        );
        for (a, b) in mid {
            if after {
                assert!(*a > edge + 0.5, "{split:?}: past {edge}: {mid:?}");
            } else {
                assert!(*b < edge - 0.5, "{split:?}: before {edge}: {mid:?}");
            }
        }
        let (_, end, held_end) = &frames[2];
        assert!(
            held_end.is_empty(),
            "{split:?}: no held frame once it ends: {held_end:?}"
        );
        assert!(
            spans_whole(end, *lo, *hi),
            "{split:?}: the new pane shows whole at the end: {end:?} over {lo}..{hi}"
        );
    }
    // Under reduced motion the new pane is whole on its first frame.
    let fx = fixture(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.dispatch_action(fx.handle, Run::keys(CommandId::SplitRight));
    cx.run_until_parked();
    with_window(cx, &fx, |w, cx| w.render_frame(cx));
    let ((lo, hi), first, held) = reveal_look(cx, &fx, true, true);
    assert!(held.is_empty(), "reduced motion: no held frame: {held:?}");
    assert!(
        spans_whole(&first, lo, hi),
        "reduced motion: whole at once: {first:?}"
    );
}

/// USER-7 (the maintainer's request 2026-12-20, beyond the WebView, which
/// closes at once): a pane closing out of a split slides away. The
/// survivor takes the keyboard at once and spans the split; the closing pane, in its old box over it, is covered from the
/// divider's side over the split's 220ms; then it leaves its tab and the
/// window redraws (the maintainer's recording: it waited for an input). A
/// command during the close finds it gone; under reduced motion it goes at
/// once.
#[gpui_kit::test]
fn a_closing_pane_is_covered_from_the_dividers_side(cx: &mut TestAppContext) {
    let panes = |cx: &mut TestAppContext, fx: &Fixture| {
        fx.ws
            .read_with(cx, |ws, _| ws.workspace().active_tab().panes().len())
    };
    let active = |cx: &mut TestAppContext, fx: &Fixture| {
        fx.ws.read_with(cx, |ws, _| ws.workspace().active_pane())
    };
    for (split, row, after) in [
        (CommandId::SplitRight, true, true),
        (CommandId::SplitLeft, true, false),
        (CommandId::SplitDown, false, true),
    ] {
        let fx = fixture(cx);
        cx.update(|cx| cx.set_reduce_motion(false));
        cx.dispatch_action(fx.handle, Run::keys(split));
        cx.executor().advance_clock(Duration::from_millis(400));
        cx.run_until_parked();
        with_window(cx, &fx, |w, cx| w.render_frame(cx));
        assert_eq!(active(cx, &fx), 2, "the new pane is active");

        cx.dispatch_action(fx.handle, Run::keys(CommandId::ClosePane));
        cx.run_until_parked();
        assert_eq!(
            active(cx, &fx),
            1,
            "{split:?}: the survivor takes over at once"
        );
        let survivor_span = |cx: &mut TestAppContext| {
            with_window(cx, &fx, |w, _| {
                let b = w.find("pane-frame-1".to_string()).bounds();
                if row {
                    (f32::from(b.origin.x), f32::from(b.origin.x + b.size.width))
                } else {
                    (f32::from(b.origin.y), f32::from(b.origin.y + b.size.height))
                }
            })
        };
        let mut frames = Vec::new();
        for ms in [0, 110] {
            cx.executor().advance_clock(Duration::from_millis(ms));
            cx.run_until_parked();
            with_window(cx, &fx, |w, cx| w.render_frame(cx));
            frames.push((reveal_look(cx, &fx, row, after), survivor_span(cx)));
        }
        let (((lo, hi), first, _), (s_lo, s_hi)) = &frames[0];
        assert!(
            spans_whole(first, *lo, *hi),
            "{split:?}: the closing pane shows whole at first: {first:?} over {lo}..{hi}"
        );
        assert!(
            *s_lo <= lo + 1.0 && *s_hi >= hi - 1.0,
            "{split:?}: the survivor spans the split at once: {s_lo}..{s_hi} under {lo}..{hi}"
        );
        let (((lo, hi), mid, _), _) = &frames[1];
        assert!(
            !mid.is_empty(),
            "{split:?}: part of the closing pane shows mid-way"
        );
        for (a, b) in mid {
            // Covered from the divider's side: what shows is its far part.
            // A rounded corner paints as a piece of its own, within it.
            if after {
                assert!(
                    *a > lo + 10.0 && *b <= hi + 1.5,
                    "{split:?}: {mid:?} over {lo}..{hi}"
                );
            } else {
                assert!(
                    *b < hi - 10.0 && *a >= lo - 1.5,
                    "{split:?}: {mid:?} over {lo}..{hi}"
                );
            }
        }
        // Its far edge still shows.
        let far = if after {
            mid.iter().map(|(_, b)| *b).fold(f32::MIN, f32::max) - hi
        } else {
            mid.iter().map(|(a, _)| *a).fold(f32::MAX, f32::min) - lo
        };
        assert!(far.abs() <= 1.5, "{split:?}: {mid:?} over {lo}..{hi}");
        assert_eq!(panes(cx, &fx), 2, "{split:?}: still in its tab mid-way");
        // It leaves on its own clock, and the window redraws without it.
        let redrawn = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = redrawn.clone();
        cx.update(|cx| cx.observe(&fx.ws, move |_, _| seen.set(true)).detach());
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        assert_eq!(panes(cx, &fx), 1, "{split:?}: the pane has left its tab");
        assert!(redrawn.get(), "{split:?}: the window redraws as it leaves");
        let gone = with_window(cx, &fx, |w, cx| {
            w.render_frame(cx);
            w.try_find("pane-frame-2".to_string()).is_none()
        });
        assert!(gone, "{split:?}: nothing of it is drawn");
    }

    // A command during the close finds the pane gone.
    let fx = fixture(cx);
    cx.update(|cx| cx.set_reduce_motion(false));
    cx.dispatch_action(fx.handle, Run::keys(CommandId::SplitRight));
    cx.executor().advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
    cx.dispatch_action(fx.handle, Run::keys(CommandId::ClosePane));
    cx.run_until_parked();
    cx.dispatch_action(fx.handle, Run::keys(CommandId::SplitDown));
    cx.run_until_parked();
    let leaves = fx
        .ws
        .read_with(cx, |ws, _| ws.workspace().active_tab().panes());
    assert_eq!(
        leaves.len(),
        2,
        "the closed pane left before the split: {leaves:?}"
    );
    assert!(!leaves.contains(&2), "{leaves:?}");

    // Under reduced motion it goes at once.
    let fx = fixture(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.dispatch_action(fx.handle, Run::keys(CommandId::SplitRight));
    cx.run_until_parked();
    cx.dispatch_action(fx.handle, Run::keys(CommandId::ClosePane));
    cx.run_until_parked();
    assert_eq!(panes(cx, &fx), 1, "reduced motion: closed at once");
}

/// USER-7 (the maintainer's checks 2026-12-20: entries gliding to their
/// new places on a close were "jarring", and a close with no slide was
/// not wanted either): while the closing pane slides away, the survivor
/// spans the split at once and lays out once, every entry in its new
/// place from the first frame.
#[gpui_kit::test]
fn a_closing_panes_survivor_lays_out_once(cx: &mut TestAppContext) {
    for split in [CommandId::SplitRight, CommandId::SplitDown] {
        let fx = fixture(cx);
        for i in 0..40 {
            fs::write(fx.root.join(format!("file{i:02}.txt")), "x").unwrap();
        }
        fx.watcher.changed(&fx.root);
        cx.executor().advance_clock(Duration::from_secs(1));
        settle(cx, &fx);
        run(cx, &fx, CommandId::ViewTiles);
        cx.update(|cx| cx.set_reduce_motion(false));
        cx.dispatch_action(fx.handle, Run::keys(split));
        cx.executor().advance_clock(Duration::from_millis(400));
        cx.run_until_parked();
        let frame_span = move |w: &mut gpui_kit::Window| {
            let b = w.find("pane-frame-1".to_string()).bounds();
            f32::from(if split == CommandId::SplitRight {
                b.size.width
            } else {
                b.size.height
            })
        };
        let half = with_window(cx, &fx, |w, cx| {
            w.render_frame(cx);
            frame_span(w)
        });
        let narrow = entry_places(cx, &fx, "pane-1");

        cx.dispatch_action(fx.handle, Run::keys(CommandId::ClosePane));
        cx.run_until_parked();
        let span = with_window(cx, &fx, |w, cx| {
            w.render_frame(cx);
            frame_span(w)
        });
        assert!(
            span > half * 1.8,
            "{split:?}: the survivor spans the split at once: {span}, from {half}"
        );
        let first = entry_places(cx, &fx, "pane-1");
        assert_ne!(first, narrow, "{split:?}: the survivor lays out anew");
        cx.executor().advance_clock(Duration::from_millis(110));
        cx.run_until_parked();
        with_window(cx, &fx, |w, cx| w.render_frame(cx));
        assert_eq!(
            entry_places(cx, &fx, "pane-1"),
            first,
            "{split:?}: its entries were in their places on the first frame"
        );
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        with_window(cx, &fx, |w, cx| w.render_frame(cx));
        assert_eq!(
            entry_places(cx, &fx, "pane-1"),
            first,
            "{split:?}: and stay there as the closing pane leaves"
        );
    }
}

/// Whether the drawn `spans` together run from `lo` to `hi`: a rounded
/// box paints as several pieces (its corners apart from its middle).
fn spans_whole(spans: &[(f32, f32)], lo: f32, hi: f32) -> bool {
    let (min, max) = spans.iter().fold((f32::MAX, f32::MIN), |(m, x), (a, b)| {
        (m.min(*a), x.max(*b))
    });
    (min - lo).abs() < 0.5 && (max - hi).abs() < 0.5
}

/// The new pane's (pane 2's) frame along the split, the drawn spans of its
/// frame's own box (clipped by its content mask), and the spans of the
/// quads as tall (or wide) as it that start outside it on the source's side
/// and reach into it (the held source frame), in logical px.
#[allow(clippy::type_complexity)]
fn reveal_look(
    cx: &mut TestAppContext,
    fx: &Fixture,
    row: bool,
    after: bool,
) -> ((f32, f32), Vec<(f32, f32)>, Vec<(f32, f32)>) {
    with_window(cx, fx, |w, _| {
        let frame = w.find("pane-frame-2".to_string()).bounds();
        let s = w.scale_factor();
        let along = |o: Point<Pixels>, z: gpui_kit::Size<Pixels>| {
            if row {
                (f32::from(o.x), f32::from(o.x + z.width))
            } else {
                (f32::from(o.y), f32::from(o.y + z.height))
            }
        };
        let across = |z: gpui_kit::Size<Pixels>| f32::from(if row { z.height } else { z.width });
        let (lo, hi) = along(frame.origin, frame.size);
        let thick = across(frame.size);
        let logical = |b: Bounds<gpui_kit::ScaledPixels>| {
            (
                point(px(b.origin.x.0 / s), px(b.origin.y.0 / s)),
                size(px(b.size.width.0 / s), px(b.size.height.0 / s)),
            )
        };
        let quads = w.painted_quads();
        let shown = quads
            .iter()
            .filter_map(|q| {
                let (o, z) = logical(q.bounds);
                let (a, b) = along(o, z);
                let same =
                    (a - lo).abs() < 1.0 && (b - hi).abs() < 1.0 && (across(z) - thick).abs() < 1.0;
                let (mo, mz) = logical(q.content_mask.bounds);
                let (ma, mb) = along(mo, mz);
                let (a, b) = (a.max(ma), b.min(mb));
                (same && b - a > 0.5).then_some((a, b))
            })
            .collect();
        let held = quads
            .iter()
            .filter_map(|q| {
                let (o, z) = logical(q.bounds);
                let (a, b) = along(o, z);
                let from_source = if after {
                    a < lo - 0.5 && b > lo + 0.5
                } else {
                    b > hi + 0.5 && a < hi - 0.5
                };
                ((across(z) - thick).abs() < 1.0 && from_source).then_some((a, b))
            })
            .collect();
        ((lo, hi), shown, held)
    })
}

/// RN-11, `pane-creation-motion.spec.ts` ("a split source reflows on its
/// first frame and glides entries into place", #1718): the split source
/// lays out at its new size at once, and each moved entry is painted where
/// it was on the first frame, between there and its new place part way,
/// and exactly in its new place at the end, with no entry missing on any
/// frame. The new pane's entries are in place from its first frame. In
/// Tiles a split to the right narrows the grid; in List a split down
/// shortens the column flow.
#[gpui_kit::test]
fn a_split_source_glides_its_entries_to_their_reflowed_places(cx: &mut TestAppContext) {
    for (view, split) in [
        (CommandId::ViewTiles, CommandId::SplitRight),
        (CommandId::ViewList, CommandId::SplitDown),
    ] {
        let fx = fixture(cx);
        for i in 0..40 {
            fs::write(fx.root.join(format!("file{i:02}.txt")), "x").unwrap();
        }
        fx.watcher.changed(&fx.root);
        cx.executor().advance_clock(Duration::from_secs(1));
        settle(cx, &fx);
        run(cx, &fx, view);
        let before = entry_places(cx, &fx, "pane-1");
        assert!(before.len() > 10, "{view:?}: {before:?}");
        cx.update(|cx| cx.set_reduce_motion(false));
        cx.dispatch_action(fx.handle, Run::keys(split));
        let mut frames = Vec::new();
        let mut incoming = Default::default();
        for ms in [0, 40, 40, 40, 40, 160] {
            cx.executor().advance_clock(Duration::from_millis(ms));
            cx.run_until_parked();
            with_window(cx, &fx, |w, cx| w.render_frame(cx));
            frames.push(entry_places(cx, &fx, "pane-1"));
            if frames.len() == 1 {
                incoming = entry_places(cx, &fx, "pane-2");
            }
        }
        let (first, end) = (&frames[0], frames.last().unwrap());
        let incoming_first = incoming;
        // Entries that moved by more than a tile's breadth.
        let moved: Vec<&String> = before
            .keys()
            .filter(|k| {
                end.get(*k).is_some_and(|to| {
                    let from = before[*k];
                    (to.0 - from.0).abs() + (to.1 - from.1).abs() > 30.
                })
            })
            .collect();
        assert!(!moved.is_empty(), "{view:?}: the split reflows the source");
        for key in &moved {
            let (from, to) = (before[*key], end[*key]);
            let at0 = first[*key];
            assert!(
                (at0.0 - from.0).abs() < 1. && (at0.1 - from.1).abs() < 1.,
                "{view:?} {key}: painted where it was on the first frame: {at0:?} vs {from:?}"
            );
            for (i, frame) in frames.iter().enumerate() {
                let at = frame
                    .get(*key)
                    .copied()
                    .unwrap_or_else(|| panic!("{view:?} {key}: drawn on frame {i}"));
                let between = |a: f32, f: f32, t: f32| a >= f.min(t) - 0.5 && a <= f.max(t) + 0.5;
                assert!(
                    between(at.0, from.0, to.0) && between(at.1, from.1, to.1),
                    "{view:?} {key}: frame {i} at {at:?} between {from:?} and {to:?}"
                );
            }
            // The clock starts on the first frame, which already has the
            // places: 40ms in, the eased share of the way and no more.
            let left = 1.0 - explorer_gpui::domain::entry_reflow::easing(40.0 / 220.0);
            let want = (to.0 + (from.0 - to.0) * left, to.1 + (from.1 - to.1) * left);
            let at40 = frames[1][*key];
            assert!(
                (at40.0 - want.0).abs() < 1. && (at40.1 - want.1).abs() < 1.,
                "{view:?} {key}: at 40ms {at40:?}, eased {want:?}"
            );
            let mid = frames[2][*key];
            let d = |p: (f32, f32)| (p.0 - to.0).abs() + (p.1 - to.1).abs();
            assert!(
                d(mid) > 1. && d(mid) < d(from) - 1.,
                "{view:?} {key}: part way at 80ms: {mid:?} from {from:?} to {to:?}"
            );
        }
        // The end is exact and still: the grid's rules hold, and nothing
        // moves on.
        cx.executor().advance_clock(Duration::from_millis(100));
        with_window(cx, &fx, |w, cx| w.render_frame(cx));
        assert_eq!(&entry_places(cx, &fx, "pane-1"), end, "{view:?}: settled");
        let source = cx.read_entity(&fx.ws, |ws, _| ws.pane(1).expect("pane 1").clone());
        let surface = with_window(cx, &fx, |w, cx| {
            common::layout::pane_surface(w, source.read(cx), cx)
        });
        common::layout::assert_clean(&surface, &format!("{view:?} after the glide"));
        // The new pane's entries were in place from its first frame.
        assert_eq!(
            incoming_first,
            entry_places(cx, &fx, "pane-2"),
            "{view:?}: the new pane"
        );
        cx.update(|cx| cx.set_reduce_motion(true));
    }
}

/// The frames of panes `ids`, as the last frame laid them out.
fn frames_in(w: &mut gpui_kit::Window, ids: &[&str]) -> Vec<(f32, f32, f32, f32)> {
    ids.iter()
        .map(|id| {
            let b = w.find(id.to_string()).bounds();
            let o = b.origin;
            (
                o.x.into(),
                o.y.into(),
                b.size.width.into(),
                b.size.height.into(),
            )
        })
        .collect()
}

/// A split lays its panes out at their ratio on its first frame
/// (`PaneSplit.svelte`'s flex basis): no pane, navigation bar or grid
/// shifts once the split has drawn. Both axes, and a split nested in one.
#[gpui_kit::test]
fn a_split_draws_its_panes_at_their_final_size_on_its_first_frame(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    settle(cx, &fx);
    for (split, ids) in [
        (CommandId::SplitRight, &["pane-frame-1", "pane-frame-2"][..]),
        (
            CommandId::SplitDown,
            &["pane-frame-1", "pane-frame-2", "pane-frame-3"][..],
        ),
    ] {
        // The split's first frame, drawn before anything it schedules runs.
        let first = cx
            .update_window(fx.handle, |_, w, cx| {
                fx.ws.update(cx, |ws, cx| ws.run(split, w, cx));
                w.render_frame(cx);
                frames_in(w, ids)
            })
            .unwrap();
        settle(cx, &fx);
        cx.executor().advance_clock(Duration::from_secs(1));
        settle(cx, &fx);
        with_window(cx, &fx, |w, cx| w.render_frame(cx));
        let settled = with_window(cx, &fx, |w, _| frames_in(w, ids));
        for ((id, a), b) in ids.iter().zip(&first).zip(&settled) {
            let near = |p: f32, q: f32| (p - q).abs() < 0.5;
            assert!(
                near(a.0, b.0) && near(a.1, b.1) && near(a.2, b.2) && near(a.3, b.3),
                "{split:?} {id}: first frame {a:?}, settled {b:?}"
            );
        }
    }
}

/// RN-11 (`finishEntryReflows`): a scroll during a split's glide ends it,
/// so the entries are drawn in their places at once instead of gliding
/// toward viewport positions the scroll made stale.
#[gpui_kit::test]
fn a_scroll_during_the_split_glide_puts_entries_in_their_places(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for i in 0..60 {
        fs::write(fx.root.join(format!("file{i:02}.txt")), "x").unwrap();
    }
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx, &fx);
    run(cx, &fx, CommandId::ViewTiles);
    cx.update(|cx| cx.set_reduce_motion(false));
    cx.dispatch_action(fx.handle, Run::keys(CommandId::SplitRight));
    cx.executor().advance_clock(Duration::from_millis(40));
    with_window(cx, &fx, |w, cx| w.render_frame(cx));
    let gliding = entry_places(cx, &fx, "pane-1");
    let key = gliding.keys().min().expect("an entry").clone();
    with_window(cx, &fx, |w, cx| {
        w.within("pane-1").scroll(
            SharedString::from(key),
            ScrollDelta::Pixels(point(px(0.), px(-120.))),
            cx,
        )
    });
    let scrolled = entry_places(cx, &fx, "pane-1");
    assert_ne!(scrolled, gliding, "the grid scrolled");
    cx.executor().advance_clock(Duration::from_millis(400));
    with_window(cx, &fx, |w, cx| w.render_frame(cx));
    assert_eq!(
        scrolled,
        entry_places(cx, &fx, "pane-1"),
        "in place from the scroll on"
    );
}

// ── Fix-history rules (batch SCAR2) ────────────────────────────────────────

/// `c44d33e22`: Quick Open walks from the active pane's folder, not from
/// home, so what sits under the folder being browsed is always found.
#[gpui_kit::test]
fn quick_open_walks_from_the_panes_folder_not_home(cx: &mut TestAppContext) {
    let elsewhere = tempfile::tempdir().unwrap();
    let home = s(&explorer_gpui::domain::wire::canonicalize(elsewhere.path()).unwrap());
    let fx = fixture_with(cx, move |state| state.home = home);
    cx.executor().allow_parking();
    fs::create_dir_all(fx.root.join("alpha/deep")).unwrap();
    fs::write(fx.root.join("alpha/deep/needle-cwd.txt"), "x").unwrap();
    keys(cx, &fx, "ctrl-p");
    type_text(cx, &fx, "needle-cwd");
    cx.executor().advance_clock(Duration::from_millis(200));
    wait_for(cx, &fx, "the walk", |cx, fx| !quick_open_searching(cx, fx));
    assert_eq!(quick_open_labels(cx, &fx), ["needle-cwd.txt"]);
}

/// L:1593: a folder written without pause (build output, a download)
/// still refreshes: the first pending change fixes the rescan's deadline,
/// so a stream of changes cannot hold it off for as long as it lasts.
#[gpui_kit::test]
fn a_folder_written_continuously_still_refreshes(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("growing.log"), "x").unwrap();
    // A change every 100 ms, for longer than the debounce many times over.
    for _ in 0..10 {
        fx.watcher.changed(&fx.root);
        cx.executor().advance_clock(Duration::from_millis(100));
        settle(cx, &fx);
    }
    assert!(
        names(cx, &fx).contains(&"growing.log".to_string()),
        "listed while the writes go on: {:?}",
        names(cx, &fx)
    );
}

/// `1b8c576d0`: a refresh keeps the rows on screen until the new listing
/// lands; it never blanks the list or shows "Loading..." over it.
#[gpui_kit::test]
fn a_refresh_keeps_the_rows_until_the_new_listing_lands(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update(|cx| cx.global_mut::<AppState>().listing_latency = Duration::from_millis(1000));
    fs::write(fx.root.join("fresh.txt"), "x").unwrap();
    keys(cx, &fx, "f5");
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx, &fx);
    assert!(pane(cx, &fx, |st| st.is_loading()), "the read is in flight");
    assert!(
        drawn(cx, &fx, entry_id(&fx.root.join("notes.txt"))),
        "the old rows stay drawn"
    );
    assert!(
        !all_texts(cx, &fx).iter().any(|t| t == "Loading..."),
        "no loading message over them"
    );
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx, &fx);
    assert!(names(cx, &fx).contains(&"fresh.txt".to_string()));
}

/// R:state-07: a folder's refresh cadence is its own. After a watcher
/// rescan of the folder just left, the new folder's first change is
/// listed after the debounce, not held for the old folder's minimum
/// interval.
#[gpui_kit::test]
fn a_new_folders_first_change_is_not_held_by_the_last_folders_cadence(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    fs::write(fx.root.join("one.log"), "x").unwrap();
    fx.watcher.changed(&fx.root);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(names(cx, &fx).contains(&"one.log".to_string()));
    let alpha = fx.root.join("alpha");
    let target = s(&alpha);
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |p, cx| p.navigate(&target, cx))
    });
    settle(cx, &fx);
    assert_eq!(path(cx, &fx), s(&alpha));
    fs::write(alpha.join("two.log"), "x").unwrap();
    fx.watcher.changed(&alpha);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert_eq!(names(cx, &fx), ["two.log"]);
}

/// A:046, `3c3860740`: a tab that is not shown keeps following its folder.
/// An outside change there is listed while another tab is shown, and a
/// paste in the shown tab that moves a file cut in the hidden one drops it
/// from the hidden tab's listing (and its cut mark with it).
#[gpui_kit::test]
fn a_tab_in_the_background_follows_its_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let first = fx
        .ws
        .read_with(cx, |ws, _| ws.workspace().active_tab().panes()[0]);
    let hidden_names = |cx: &mut TestAppContext| {
        fx.ws.read_with(cx, |ws, cx| {
            let st = &ws.pane(first).expect("the first tab's pane").read(cx).state;
            (0..st.len())
                .map(|i| explorer_gpui::domain::paths::basename(&st.path_at(i)).to_string())
                .collect::<Vec<_>>()
        })
    };
    select(cx, &fx, "n");
    keys(cx, &fx, "ctrl-x");
    assert!(is_cut(cx, &fx.root.join("notes.txt")));
    keys(cx, &fx, "ctrl-t");
    assert_eq!(tab_count(cx, &fx), 2);
    let alpha = s(&fx.root.join("alpha"));
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |p, cx| p.navigate(&alpha, cx))
    });
    settle(cx, &fx);
    assert_eq!(path(cx, &fx), alpha);

    fs::write(fx.root.join("outside.log"), "x").unwrap();
    assert_eq!(
        fx.watcher.changed(&fx.root),
        1,
        "the hidden tab still watches its folder"
    );
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &fx);
    assert!(
        hidden_names(cx).contains(&"outside.log".to_string()),
        "{:?}",
        hidden_names(cx)
    );

    keys(cx, &fx, "ctrl-v");
    assert!(fx.root.join("alpha/notes.txt").is_file());
    assert!(
        !hidden_names(cx).contains(&"notes.txt".to_string()),
        "the hidden tab re-read its folder: {:?}",
        hidden_names(cx)
    );
    assert!(!is_cut(cx, &fx.root.join("notes.txt")));
}

/// A:146: the file menu opens for the right-clicked row in every view,
/// and a second right-click on another row opens it again for that row
/// (its Copy Path copies that row's path).
#[gpui_kit::test]
fn the_context_menu_opens_for_the_right_clicked_row_in_every_view(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        run(cx, &fx, view);
        for name in ["notes.txt", "zeta.md"] {
            // Open, Open with…, ─, Cut, Copy, Copy Path
            menu_item(cx, &fx, name, 5);
            settle(cx, &fx);
            let text = cx.read_from_clipboard().and_then(|c| c.text());
            assert_eq!(
                text.as_deref(),
                Some(s(&fx.root.join(name)).as_str()),
                "{view:?}: {name}"
            );
            assert!(!menu_open(cx, &fx), "{view:?}: the menu closed");
        }
    }
}

/// A:210, `0feffaecc`: a large folder draws only the rows in view, in
/// every view (the Details grid once drew every row, #469).
#[gpui_kit::test]
fn every_view_draws_only_the_rows_in_view(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let many = fx.root.join("many");
    fs::create_dir(&many).unwrap();
    for i in 0..3000 {
        fs::write(many.join(format!("f{i:04}.txt")), "").unwrap();
    }
    let target = s(&many);
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |p, cx| p.navigate(&target, cx))
    });
    settle(cx, &fx);
    assert_eq!(names(cx, &fx).len(), 3000);
    for view in [
        CommandId::ViewDetails,
        CommandId::ViewList,
        CommandId::ViewTiles,
    ] {
        run(cx, &fx, view);
        let shown = with_window(cx, &fx, |w, _| {
            (0..3000)
                .filter(|i| {
                    w.try_find(SharedString::from(entry_id(
                        &many.join(format!("f{i:04}.txt")),
                    )))
                    .is_some()
                })
                .count()
        });
        assert!(shown > 0 && shown < 300, "{view:?} drew {shown} rows");
    }
}

/// R:comp-03: pointer hover on a file row, a sidebar row and a tab is
/// full strength on the frame the pointer arrives, never eased in.
#[gpui_kit::test]
fn hover_feedback_is_full_strength_on_its_first_frame(cx: &mut TestAppContext) {
    use gpui_kit::InputEvent as _;
    let fx = fixture(cx);
    keys(cx, &fx, "ctrl-t");
    let away = point(px(1100.), px(780.));
    let move_to = |cx: &mut TestAppContext, at: Point<Pixels>| {
        with_window(cx, &fx, |w, cx| {
            w.dispatch_event(
                gpui_kit::MouseMoveEvent {
                    position: at,
                    pressed_button: None,
                    modifiers: gpui_kit::Modifiers::default(),
                }
                .to_platform_input(),
                cx,
            );
            w.render_frame(cx);
        });
    };
    let targets: [(&str, ElementId); 3] = [
        (
            "file row",
            SharedString::from(entry_id(&fx.root.join("notes.txt"))).into(),
        ),
        ("sidebar row", SharedString::from("side-Bookmarks-0").into()),
        ("tab", ("tab", 0usize).into()),
    ];
    for (what, id) in targets {
        move_to(cx, away);
        settle(cx, &fx);
        let b = find_bounds(cx, &fx, id);
        let probe = (f32::from(b.left()) + 6., f32::from(b.center().y));
        let rest = top_colour(cx, &fx, probe);
        move_to(cx, point(px(probe.0), px(probe.1)));
        let first = top_colour(cx, &fx, probe);
        cx.executor().advance_clock(Duration::from_secs(1));
        settle(cx, &fx);
        let settled = top_colour(cx, &fx, probe);
        assert_ne!(first, rest, "{what}: the hover shows on the first frame");
        assert_eq!(first, settled, "{what}: at full strength at once");
    }
}

/// A:052, `a44bdfc30`: an inserted or ejected drive shows in the sidebar
/// when the platform reports the change, not at the next backstop poll.
#[gpui_kit::test]
fn a_drive_change_reaches_the_sidebar_without_waiting_for_the_poll(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let listed: Arc<Mutex<Vec<explorer_platform::files::drives::Drive>>> = Arc::default();
    let source = listed.clone();
    let changed = cx.update(|cx| {
        ui::drives::follow(
            cx,
            || Duration::from_secs(3600),
            move || {
                let now = source.lock().unwrap().clone();
                async move { Ok::<_, String>(now) }
            },
        )
    });
    settle(cx, &fx);
    let usb = "side-Removable Drives-0".to_string();
    assert!(!drawn(cx, &fx, usb.clone()));
    *listed.lock().unwrap() = vec![removable(Some(&fx.root.join("alpha")))];
    changed.unbounded_send(()).unwrap();
    settle(cx, &fx);
    assert!(drawn(cx, &fx, usb.clone()), "inserted");
    listed.lock().unwrap().clear();
    changed.unbounded_send(()).unwrap();
    settle(cx, &fx);
    assert!(!drawn(cx, &fx, usb.clone()), "ejected");
}

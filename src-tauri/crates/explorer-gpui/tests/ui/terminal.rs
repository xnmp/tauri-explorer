//! Headless UI tests for the integrated terminal (`e2e/terminal-panel.spec.ts`,
//! `terminal-resize-contract.spec.ts`, `e2e-tauri/specs/terminal.spec.ts`)
//! against a REAL shell in a real PTY (`/bin/sh`, no window: a PTY is not a
//! display). Assertions read what the panel painted and what the shell
//! printed back.
//!
//! PTY output arrives from the platform's threads, so waits run the
//! scheduler in real time, bounded (`src-tauri/CLAUDE.md` § PTY tests): a
//! transcript is complete only once the output channel closed as well as
//! the shell exited, and input is written only after the first prompt.
//!
//! Unix only: the tests script `/bin/sh` (`stty`, `od`, `dd`, `awk`, `$PS1`)
//! over a Unix PTY, where Windows runs `cmd.exe` behind ConPTY.
#![cfg(unix)]

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, InputEvent as _, Point,
    SharedString, TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

/// The shell every test runs: `/bin/sh`, reading no user startup files
/// (the platform spawns `$SHELL`; #883). Set once per test process, before
/// any spawn, to the same value from every thread.
fn hermetic_shell() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: every test sets the same values before spawning a shell.
        unsafe {
            std::env::set_var("SHELL", "/bin/sh");
            std::env::remove_var("ENV");
            std::env::set_var("PS1", "READY> ");
        }
    });
}

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

fn s(p: &Path) -> String {
    common::wire(p)
}

fn fixture(cx: &mut TestAppContext) -> Fixture {
    fixture_with(cx, |_| {})
}

fn fixture_with(cx: &mut TestAppContext, configure: impl FnOnce(&mut AppState)) -> Fixture {
    hermetic_shell();
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    fs::write(root.join("it's here.txt"), "hello-from-file\n").unwrap();
    let start = s(&root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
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

/// Types `text` key by key (letters, digits, spaces, `-`, `.`).
fn type_keys(cx: &mut TestAppContext, fx: &Fixture, text: &str) {
    let strokes: Vec<String> = text
        .chars()
        .map(|c| match c {
            ' ' => "space".to_string(),
            c => c.to_string(),
        })
        .collect();
    keys(cx, fx, &strokes.join(" "));
}

/// Runs the scheduler and paints until `done` holds, for up to 10 s of real
/// time.
fn wait_until(
    cx: &mut TestAppContext,
    fx: &Fixture,
    what: &str,
    mut done: impl FnMut(&mut TestAppContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        settle(cx, fx);
        if done(cx) {
            return;
        }
        if Instant::now() >= deadline {
            let model = terminal(cx, fx)
                .map(|t| t.read_with(cx, |t, _| (t.screen_text(), t.grid_size(), t.exited())));
            panic!(
                "timed out waiting for {what}; screen:\n{}\nmodel: {model:?}",
                screen(cx, fx)
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The terminal lines as painted.
fn painted(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let want = gpui_kit::ElementId::from(SharedString::from("terminal-grid"));
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

fn screen(cx: &mut TestAppContext, fx: &Fixture) -> String {
    painted(cx, fx).join("\n")
}

fn terminal(cx: &mut TestAppContext, fx: &Fixture) -> Option<Entity<ui::terminal::TerminalPanel>> {
    fx.ws.read_with(cx, |ws, _| ws.terminal())
}

fn visible(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    cx.update_window(fx.handle, |_, w, _| w.try_find("terminal-panel").is_some())
        .unwrap()
}

fn terminal_focused(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    let t = terminal(cx, fx).expect("terminal");
    cx.update_window(fx.handle, |_, w, cx| {
        t.read(cx).focus_handle().is_focused(w)
    })
    .unwrap()
}

/// Terminal Here's keys as bound now: Ctrl+` on a fresh profile, Alt+M T
/// on one the keybinding ledger pinned ([`pin_legacy_chords`]).
fn toggle_keys(cx: &mut TestAppContext) -> String {
    cx.read(|cx| ui::actions::shortcut(cx, CommandId::OpenTerminal))
        .expect("Terminal Here is bound")
}

/// A profile from before #2105: the keybinding ledger pinned the old
/// chords (Alt+M T, Alt+M B, …), as `pinLegacyChords` does in
/// `e2e/terminal-panel.spec.ts`, for tests of chord semantics.
fn pin_legacy_chords(state: &mut AppState) {
    state.store.keybindings =
        explorer_gpui::domain::keybinding_migration::migrate(&state.store.keybindings, 0, true)
            .bindings;
}

/// Terminal Here's keys, then the first prompt.
fn open_terminal(cx: &mut TestAppContext, fx: &Fixture) -> Entity<ui::terminal::TerminalPanel> {
    let toggle = toggle_keys(cx);
    keys(cx, fx, &toggle);
    wait_until(cx, fx, "the first prompt", |cx| {
        painted(cx, fx).iter().any(|l| l.starts_with("READY>"))
    });
    terminal(cx, fx).expect("terminal")
}

fn prompts(cx: &mut TestAppContext, fx: &Fixture) -> usize {
    painted(cx, fx)
        .iter()
        .filter(|l| l.starts_with("READY>"))
        .count()
}

/// Runs `command` by typing it and Enter, and waits for its next prompt.
fn run_command(cx: &mut TestAppContext, fx: &Fixture, command: &str) {
    let before = prompts(cx, fx);
    type_keys(cx, fx, command);
    keys(cx, fx, "enter");
    wait_until(cx, fx, command, |cx| prompts(cx, fx) > before);
}

fn focus_files(cx: &mut TestAppContext, fx: &Fixture) {
    let ws = fx.ws.clone();
    cx.update_window(fx.handle, |_, w, cx| {
        let pane = ws.read(cx).active_pane();
        pane.update(cx, |p, cx| p.focus(w, cx));
    })
    .unwrap();
    settle(cx, fx);
}

/// DEVSYNC-1 (`terminal-panel.spec.ts` "Ctrl+` opens the panel ... and
/// toggles it closed", "Ctrl+` toggles the terminal while it is focused
/// (#608)"): on a fresh profile Ctrl+` opens a live shell, hides it from
/// the focused shell and shows the same shell again; the backquote never
/// reaches the shell. (That the Ctrl+K chords are the shell's is
/// `vscode_default_shortcuts_typed_in_a_focused_terminal_reach_the_shell`.)
#[gpui_kit::test]
fn ctrl_backquote_opens_a_live_shell_and_toggles_it_from_the_focused_shell(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    assert_eq!(toggle_keys(cx), "ctrl-`");
    let panel = open_terminal(cx, &fx);
    assert!(terminal_focused(cx, &fx), "the shell has the keyboard");
    let id = panel.read_with(cx, |p, _| p.terminal_id());
    keys(cx, &fx, "ctrl-`");
    assert!(!visible(cx, &fx), "hidden from the focused shell");
    keys(cx, &fx, "ctrl-`");
    assert!(visible(cx, &fx));
    assert_eq!(panel.read_with(cx, |p, _| p.terminal_id()), id);
    run_command(cx, &fx, "echo still-alive");
    assert!(
        painted(cx, &fx)
            .iter()
            .any(|l| l == "READY> echo still-alive"),
        "{:?}",
        painted(cx, &fx)
    );
}

/// Runs `od` on the shell's raw input, presses `keystrokes` and returns
/// the hex of the `count` bytes the shell read (`"02 12"`). Raw mode
/// keeps the line discipline from acting on control bytes (Ctrl+R is
/// reprint, Ctrl+S XOFF), so `od` sees exactly what the panel sent.
fn shell_reads(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str, count: usize) -> String {
    type_keys(
        cx,
        fx,
        &format!("stty raw -echo; echo armed; od -An -tx1 -N{count}; stty sane; echo read-done"),
    );
    keys(cx, fx, "enter");
    wait_until(cx, fx, "raw input", |cx| {
        painted(cx, fx).iter().any(|l| l.trim() == "armed")
    });
    keys(cx, fx, keystrokes);
    wait_until(cx, fx, "od's output", |cx| {
        painted(cx, fx).iter().any(|l| l.trim() == "read-done")
    });
    let lines = painted(cx, fx);
    let armed = lines.iter().rposition(|l| l.trim() == "armed").unwrap();
    let done = lines.iter().rposition(|l| l.trim() == "read-done").unwrap();
    lines[armed + 1..done]
        .iter()
        .flat_map(|l| l.split_whitespace())
        .collect::<Vec<_>>()
        .join(" ")
}

/// DEVSYNC-1 on a fresh profile (`domain/terminal-keys.ts`): a focused
/// terminal owns every key but Quick Open, the palette, the tab keys and
/// the toggle. The new VSCode defaults Ctrl+B, Ctrl+R, Ctrl+Shift+G and
/// Ctrl+K Ctrl+T are explorer shortcuts, so their bytes reach the shell
/// and the explorer does nothing.
#[gpui_kit::test]
fn vscode_default_shortcuts_typed_in_a_focused_terminal_reach_the_shell(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_terminal(cx, &fx);
    let sidebar = |cx: &mut TestAppContext| {
        fx.ws
            .read_with(cx, |_, cx| AppState::get(cx).settings.show_sidebar)
    };
    let shown = sidebar(cx);
    let read = shell_reads(cx, &fx, "ctrl-b ctrl-r ctrl-shift-g ctrl-k ctrl-t", 5);
    assert_eq!(read, "02 12 07 0b 14", "the shell read every press");
    assert_eq!(sidebar(cx), shown, "Ctrl+B did not toggle the sidebar");
    assert!(
        fx.ws.read_with(cx, |ws, _| ws.picker().is_none()),
        "Ctrl+R did not open Open Recent"
    );
    assert!(
        fx.ws.read_with(cx, |ws, _| ws.theme_picker().is_none()),
        "Ctrl+K Ctrl+T did not open the theme picker"
    );
    let scm = cx
        .update_window(fx.handle, |_, w, _| w.try_find("scm-panel").is_some())
        .unwrap();
    assert!(!scm, "Ctrl+Shift+G did not open Source Control");
    assert!(terminal_focused(cx, &fx));
}

#[gpui_kit::test]
fn alt_m_t_opens_a_live_shell_and_toggles_it_without_ending_it(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, pin_legacy_chords);
    assert!(!visible(cx, &fx), "no panel at first");
    let panel = open_terminal(cx, &fx);
    assert!(visible(cx, &fx));
    assert!(terminal_focused(cx, &fx), "the shell has the keyboard");
    let id = panel.read_with(cx, |p, _| p.terminal_id());
    // From the focused terminal, the chord still hides it (#608)...
    keys(cx, &fx, "alt-m t");
    assert!(!visible(cx, &fx), "hidden");
    // ...and from the files it shows it again, the same shell (#250).
    keys(cx, &fx, "alt-m t");
    assert!(visible(cx, &fx));
    assert_eq!(panel.read_with(cx, |p, _| p.terminal_id()), id);
    run_command(cx, &fx, "echo still-alive");
    assert!(painted(cx, &fx).iter().any(|l| l == "still-alive"));
    // `C:175b99bcb`: the chord's keys never reached the shell, so the line
    // holds only what was typed.
    assert!(
        painted(cx, &fx)
            .iter()
            .any(|l| l == "READY> echo still-alive"),
        "{:?}",
        painted(cx, &fx)
    );
}

/// The parity harness's `terminal` scene, key for key: Ctrl+Shift+P, the
/// label typed as keystrokes, Enter. "Toggle Terminal Follows Explorer"
/// ties with "Toggle Terminal" on score; the WebView lists its generated
/// setting toggles after the hand-written view commands, so the exact
/// command is highlighted and Enter opens the panel with the keyboard
/// (docs/lessons/2022-gpui-palette-tie-registry-order.md).
#[gpui_kit::test]
fn toggle_terminal_typed_into_the_palette_opens_and_focuses_the_panel(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let follows = cx.read(|cx| AppState::get(cx).settings.terminal_follows_explorer);
    keys(cx, &fx, "ctrl-shift-p");
    type_keys(cx, &fx, "Toggle Terminal");
    let highlighted = fx.ws.read_with(cx, |ws, cx| {
        ws.picker().and_then(|p| p.read(cx).selected_label())
    });
    assert_eq!(highlighted.as_deref(), Some("Toggle Terminal"));
    keys(cx, &fx, "enter");
    wait_until(cx, &fx, "the first prompt", |cx| {
        painted(cx, &fx).iter().any(|l| l.starts_with("READY>"))
    });
    assert!(visible(cx, &fx), "the panel is shown");
    assert!(terminal_focused(cx, &fx), "the shell has the keyboard");
    assert_eq!(
        cx.read(|cx| AppState::get(cx).settings.terminal_follows_explorer),
        follows,
        "no setting flipped"
    );
}

#[gpui_kit::test]
fn typed_keys_run_in_the_shell_and_its_output_is_painted(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_terminal(cx, &fx);
    run_command(cx, &fx, "echo abc-123");
    let lines = painted(cx, &fx);
    assert!(
        lines.iter().any(|l| l == "READY> echo abc-123"),
        "the command echoes at the prompt: {lines:?}"
    );
    assert!(
        lines.iter().any(|l| l == "abc-123"),
        "and its output follows"
    );
    // The shell started in the pane's folder.
    run_command(cx, &fx, "pwd");
    assert!(
        painted(cx, &fx).contains(&s(&fx.root)),
        "{:?}",
        painted(cx, &fx)
    );
}

#[gpui_kit::test]
fn a_focused_terminal_owns_explorer_shortcuts_but_not_core_navigation(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, pin_legacy_chords);
    open_terminal(cx, &fx);
    // Ctrl+C interrupts the half-typed line instead of copying files.
    type_keys(cx, &fx, "echo never");
    keys(cx, &fx, "ctrl-c");
    wait_until(cx, &fx, "the interrupted line", |cx| prompts(cx, &fx) >= 2);
    assert!(!painted(cx, &fx).iter().any(|l| l == "never"), "never ran");
    // Ctrl+F types into the shell; the filter field does not replace the
    // breadcrumbs.
    keys(cx, &fx, "ctrl-f");
    assert!(cx
        .update_window(fx.handle, |_, w, _| w.try_find("crumb-anchor").is_some())
        .unwrap());
    // Alt+M B is not the toggle chord: B goes to the shell and the sidebar
    // stays; the following T is shell input too.
    keys(cx, &fx, "alt-m b");
    keys(cx, &fx, "t");
    let sidebar = fx
        .ws
        .read_with(cx, |_, cx| AppState::get(cx).settings.show_sidebar);
    assert!(sidebar, "the sidebar did not toggle");
    assert!(visible(cx, &fx), "T did not hide the terminal");
    assert!(terminal_focused(cx, &fx));
    // Ctrl+P is core navigation: Quick Open opens.
    keys(cx, &fx, "ctrl-p");
    assert!(
        fx.ws.read_with(cx, |ws, _| ws.picker().is_some()),
        "Quick Open"
    );
}

#[gpui_kit::test]
fn alt_t_types_the_selected_path_quoted_and_focuses_the_terminal(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_terminal(cx, &fx);
    type_keys(cx, &fx, "cat ");
    // Select the file in the list, then Alt+T from there.
    focus_files(cx, &fx);
    cx.executor().advance_clock(Duration::from_secs(1));
    keys(cx, &fx, "i t");
    let selected = fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).state.operation_roots().to_vec()
    });
    assert_eq!(selected, [s(&fx.root.join("it's here.txt"))]);
    keys(cx, &fx, "alt-t");
    assert!(terminal_focused(cx, &fx), "focus moved to the terminal");
    wait_until(cx, &fx, "the inserted path", |cx| {
        painted(cx, &fx).iter().any(|l| l.contains("here.txt'"))
    });
    let quoted = format!("'{}/it'\\''s here.txt'", fx.root.display());
    assert!(
        painted(cx, &fx).iter().any(|l| l.ends_with(&quoted)),
        "quoted at the prompt, nothing run yet: {:?}",
        painted(cx, &fx)
    );
    let before = prompts(cx, &fx);
    keys(cx, &fx, "enter");
    wait_until(cx, &fx, "cat's output", |cx| prompts(cx, &fx) > before);
    assert!(painted(cx, &fx).iter().any(|l| l == "hello-from-file"));
}

#[gpui_kit::test]
fn the_terminal_follows_the_explorer_into_another_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_terminal(cx, &fx);
    let sub = s(&fx.root.join("sub"));
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&sub, cx));
    settle(cx, &fx);
    wait_until(cx, &fx, "the injected cd", |cx| {
        painted(cx, &fx).iter().any(|l| l.contains("cd '"))
    });
    run_command(cx, &fx, "pwd");
    assert!(
        painted(cx, &fx).contains(&sub),
        "the shell is in the pane's folder: {:?}",
        painted(cx, &fx)
    );
}

#[gpui_kit::test]
fn the_explorer_follows_the_shells_reported_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let panel = open_terminal(cx, &fx);
    let sub = s(&fx.root.join("sub"));
    // What a zsh or fish prompt prints after `cd sub` (OSC 7).
    panel.update(cx, |p, cx| {
        p.type_text(
            "printf '\\033]7;file://localhost%s\\007' \"$PWD/sub\"\r",
            cx,
        )
    });
    wait_until(cx, &fx, "the pane to follow", |cx| {
        fx.ws
            .read_with(cx, |ws, cx| ws.active_pane().read(cx).state.path() == sub)
    });
}

#[gpui_kit::test]
fn exit_offers_restart_which_starts_a_new_shell(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let panel = open_terminal(cx, &fx);
    let first = panel.read_with(cx, |p, _| p.terminal_id());
    run_command_no_prompt(cx, &fx, "exit");
    wait_until(cx, &fx, "exit and the end of output", |cx| {
        panel.read_with(cx, |p, _| p.exited() && p.output_closed())
    });
    assert!(cx
        .update_window(fx.handle, |_, w, _| w.try_find("terminal-exited").is_some())
        .unwrap());
    // A path dropped on the exited panel waits for the next shell instead
    // of going to the dead PTY.
    let sub = s(&fx.root.join("sub"));
    panel.update(cx, |p, cx| p.insert_paths(vec![sub.clone()], cx));
    cx.update_window(fx.handle, |_, w, cx| w.click("terminal-restart", cx))
        .unwrap();
    let typed = format!("'{sub}'");
    wait_until(cx, &fx, "a new prompt with the held path", |cx| {
        // The terminal echoes it once, before or after the prompt: the
        // shell may still be starting, and dash does not draw it again.
        !panel.read_with(cx, |p, _| p.exited())
            && screen(cx, &fx).contains("READY>")
            && painted(cx, &fx).iter().any(|l| l.contains(&typed))
    });
    assert_ne!(panel.read_with(cx, |p, _| p.terminal_id()), first);
    keys(cx, &fx, "ctrl-u");
    run_command(cx, &fx, "echo again");
    assert!(painted(cx, &fx).iter().any(|l| l == "again"));
}

fn run_command_no_prompt(cx: &mut TestAppContext, fx: &Fixture, command: &str) {
    type_keys(cx, fx, command);
    keys(cx, fx, "enter");
}

#[gpui_kit::test]
fn closing_the_window_ends_its_shell(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let panel = open_terminal(cx, &fx);
    let (owner, id) = panel.read_with(cx, |p, _| (p.owner().to_string(), p.terminal_id().unwrap()));
    drop(panel);
    cx.update_window(fx.handle, |_, w, _| w.remove_window())
        .unwrap();
    cx.run_until_parked();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let status = futures::executor::block_on(explorer_gpui::model::platform::spawn(
            explorer_platform::terminal::terminal_status(owner.clone(), id),
        ));
        if status.is_err() {
            break; // gone from the registry: its reader saw the PTY close
        }
        assert!(Instant::now() < deadline, "the shell outlived its window");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[gpui_kit::test]
fn the_grid_fits_the_panel_and_the_shell_sees_the_size(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let panel = open_terminal(cx, &fx);
    let before = panel.read_with(cx, |p, _| p.grid_size());
    assert!(before.cols > 20 && before.rows > 2, "{before:?}");
    // Drag the top edge up 100px: the panel and the grid grow, and the
    // height is saved on release.
    let edge = cx
        .update_window(fx.handle, |_, w, _| w.find("terminal-panel").bounds())
        .unwrap();
    let x = edge.origin.x + px(300.);
    // 2px inside the top edge, where the handle sits.
    let y = edge.origin.y + px(2.);
    cx.update_window(fx.handle, |_, w, cx| {
        w.drag(Point::new(x, y), Point::new(x, y - px(100.)), cx)
    })
    .unwrap();
    settle(cx, &fx);
    let saved = fx
        .ws
        .read_with(cx, |_, cx| AppState::get(cx).settings.terminal_panel_height);
    assert_eq!(
        saved, 340.0,
        "the top edge moves with the pointer's travel: 240 + 100"
    );
    let top = cx
        .update_window(fx.handle, |_, w, _| {
            w.find("terminal-panel").bounds().origin.y
        })
        .unwrap();
    assert_eq!(
        top,
        edge.origin.y - px(100.),
        "the panel's top moved with the pointer"
    );
    let after = panel.read_with(cx, |p, _| p.grid_size());
    assert!(after.rows > before.rows, "{before:?} -> {after:?}");
    // At the prompt (#929), the shell reads the new size back.
    run_command(cx, &fx, "stty size");
    let want = format!("{} {}", after.rows, after.cols);
    assert!(
        painted(cx, &fx).contains(&want),
        "stty says {want}: {:?}",
        painted(cx, &fx)
    );
}

#[gpui_kit::test]
fn the_feature_flag_hides_the_commands_and_ends_the_shell(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let panel = open_terminal(cx, &fx);
    let (owner, id) = panel.read_with(cx, |p, _| (p.owner().to_string(), p.terminal_id().unwrap()));
    drop(panel);
    cx.update(|cx| AppState::update_settings(cx, |s| s.enable_terminal = false));
    settle(cx, &fx);
    assert!(terminal(cx, &fx).is_none(), "the panel is gone");
    let deadline = Instant::now() + Duration::from_secs(10);
    while futures::executor::block_on(explorer_gpui::model::platform::spawn(
        explorer_platform::terminal::terminal_status(owner.clone(), id),
    ))
    .is_ok()
    {
        assert!(Instant::now() < deadline, "the shell outlived the flag");
        std::thread::sleep(Duration::from_millis(20));
    }
    // Toggle Terminal now opens nothing.
    cx.dispatch_action(fx.handle, Run::keys(CommandId::ToggleTerminal));
    settle(cx, &fx);
    assert!(!visible(cx, &fx));
}

#[gpui_kit::test]
fn ctrl_v_pastes_clipboard_text_into_the_shell_not_files(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_terminal(cx, &fx);
    cx.update(|cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("echo pasted-ok".into()))
    });
    keys(cx, &fx, &common::field_chord("ctrl-v"));
    wait_until(cx, &fx, "the pasted line", |cx| {
        painted(cx, &fx)
            .iter()
            .any(|l| l.ends_with("echo pasted-ok"))
    });
    let before = prompts(cx, &fx);
    keys(cx, &fx, "enter");
    wait_until(cx, &fx, "its output", |cx| prompts(cx, &fx) > before);
    assert!(painted(cx, &fx).iter().any(|l| l == "pasted-ok"));
    // No file landed in the folder.
    assert_eq!(
        fs::read_dir(&fx.root).unwrap().count(),
        2,
        "sub/ and the file"
    );
}

fn pane_path(cx: &mut TestAppContext, fx: &Fixture) -> String {
    fx.ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).state.path().to_string()
    })
}

fn rebind(cx: &mut TestAppContext, fx: &Fixture, pairs: &[(&str, &str)]) {
    let overrides = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), Some(v.to_string())))
        .collect();
    cx.update(|cx| AppState::set_keybindings(cx, overrides));
    settle(cx, fx);
}

/// Toggle Terminal (rebound to Ctrl+Alt+T, as the spec does), then the
/// first prompt.
fn open_terminal_with_ctrl_alt_t(cx: &mut TestAppContext, fx: &Fixture) {
    keys(cx, fx, "ctrl-alt-t");
    wait_until(cx, fx, "the first prompt", |cx| {
        painted(cx, fx).iter().any(|l| l.starts_with("READY>"))
    });
    assert!(terminal_focused(cx, fx));
}

/// LB:window-keyboard (`window-keyboard.spec.ts` "terminal ownership
/// retains the eligible command when Ctrl+P conflicts"): a user binding
/// that shares Quick Open's keys does not take them from a focused
/// terminal; Quick Open opens and the folder stays.
#[gpui_kit::test]
fn a_user_binding_on_ctrl_p_does_not_take_it_from_a_focused_terminal(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    rebind(
        cx,
        &fx,
        &[
            ("navigation.goUp", "Ctrl+P"),
            ("view.toggleTerminal", "Ctrl+Alt+T"),
        ],
    );
    let before = pane_path(cx, &fx);
    open_terminal_with_ctrl_alt_t(cx, &fx);
    keys(cx, &fx, "ctrl-p");
    assert!(
        fx.ws.read_with(cx, |ws, _| ws.picker().is_some()),
        "Quick Open"
    );
    assert_eq!(pane_path(cx, &fx), before, "Go Up did not run");
}

/// LB:window-keyboard ("... when Alt+M T conflicts"): the toggle chord
/// still hides the panel from a focused terminal when a user binding
/// shares it.
#[gpui_kit::test]
fn a_user_binding_on_the_toggle_chord_does_not_take_it_from_a_focused_terminal(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    rebind(
        cx,
        &fx,
        &[
            ("navigation.goUp", "Alt+M T"),
            // Pinned: the default terminal toggle is no longer a chord.
            ("general.openTerminal", "Alt+M T"),
            ("view.toggleTerminal", "Ctrl+Alt+T"),
        ],
    );
    let before = pane_path(cx, &fx);
    open_terminal_with_ctrl_alt_t(cx, &fx);
    keys(cx, &fx, "alt-m");
    keys(cx, &fx, "t");
    assert!(!visible(cx, &fx), "the chord hid the terminal");
    assert_eq!(pane_path(cx, &fx), before, "Go Up did not run");
}

/// LB:window-keyboard ("window blur cancels a chord before the next focus
/// session"): Alt+M, then leaving and coming back to the window, then T
/// does not open the terminal; a whole chord afterwards does.
#[gpui_kit::test]
fn leaving_the_window_cancels_a_started_chord(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, pin_legacy_chords);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    focus_files(cx, &fx);
    keys(cx, &fx, "alt-m");
    gpui_kit::VisualTestContext::from_window(fx.handle, cx).deactivate_window();
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    settle(cx, &fx);
    keys(cx, &fx, "t");
    assert!(!visible(cx, &fx), "T alone is not the chord");
    keys(cx, &fx, "alt-m");
    keys(cx, &fx, "t");
    assert!(visible(cx, &fx), "a whole chord still works");
}

/// As above, from a focused terminal, whose own router tracks the toggle
/// chord: leaving the window is a focus-out for GPUI, which resets it, so
/// T is then the shell's and the panel stays.
#[gpui_kit::test]
fn leaving_the_window_cancels_a_toggle_chord_started_in_the_terminal(cx: &mut TestAppContext) {
    let fx = fixture_with(cx, pin_legacy_chords);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    open_terminal(cx, &fx);
    keys(cx, &fx, "alt-m");
    gpui_kit::VisualTestContext::from_window(fx.handle, cx).deactivate_window();
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    settle(cx, &fx);
    keys(cx, &fx, "t");
    assert!(visible(cx, &fx), "T alone went to the shell");
    assert!(terminal_focused(cx, &fx));
    keys(cx, &fx, "alt-m");
    keys(cx, &fx, "t");
    assert!(!visible(cx, &fx), "a whole chord still hides it");
}

/// LB:custom-chord-recording (`custom-chord-recording.spec.ts`
/// "terminal-focused Ctrl+V M / Alt+M Ctrl+V / Alt+ArrowLeft M executes
/// the configured toggle"): a user's two-step toggle chord runs from a
/// focused terminal, its first step swallowed (Ctrl+V does not paste).
#[gpui_kit::test]
fn a_configured_toggle_chord_runs_from_a_focused_terminal(cx: &mut TestAppContext) {
    for (shortcut, prefix, suffix) in [
        ("Ctrl+V M", "ctrl-v", "m"),
        ("Alt+M Ctrl+V", "alt-m", "ctrl-v"),
        ("Alt+Left M", "alt-left", "m"),
    ] {
        let fx = fixture(cx);
        let before = pane_path(cx, &fx);
        open_terminal(cx, &fx);
        let overrides = [
            (
                "general.openTerminal".to_string(),
                Some(shortcut.to_string()),
            ),
            ("edit.paste".to_string(), None),
        ]
        .into_iter()
        .collect();
        cx.update(|cx| AppState::set_keybindings(cx, overrides));
        settle(cx, &fx);
        assert!(terminal_focused(cx, &fx), "{shortcut}");
        keys(cx, &fx, prefix);
        assert!(visible(cx, &fx), "{shortcut}: the first step alone");
        keys(cx, &fx, suffix);
        assert!(!visible(cx, &fx), "{shortcut}: the chord hid the terminal");
        assert_eq!(
            pane_path(cx, &fx),
            before,
            "{shortcut}: Alt+Left did not go back"
        );
    }
}

/// KIT2 review: a toggle bound on Ctrl also fires on Cmd from a focused
/// terminal, as `matchesShortcut` lets "Ctrl" match either: Cmd+` hides
/// and shows the shell, and a two-step toggle whose second step is
/// "Ctrl+V" ends on Cmd+V.
#[gpui_kit::test]
fn a_ctrl_toggle_also_fires_on_cmd_from_a_focused_terminal(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_terminal(cx, &fx);
    assert!(terminal_focused(cx, &fx));
    keys(cx, &fx, "cmd-`");
    assert!(!visible(cx, &fx), "Cmd+` hid the terminal");
    keys(cx, &fx, "cmd-`");
    assert!(visible(cx, &fx), "and showed it again");
    let overrides = [(
        "general.openTerminal".to_string(),
        Some("Alt+M Ctrl+V".to_string()),
    )]
    .into_iter()
    .collect();
    cx.update(|cx| AppState::set_keybindings(cx, overrides));
    settle(cx, &fx);
    assert!(terminal_focused(cx, &fx));
    keys(cx, &fx, "alt-m");
    assert!(visible(cx, &fx), "the first step alone");
    keys(cx, &fx, "cmd-v");
    assert!(!visible(cx, &fx), "Alt+M Cmd+V hid the terminal");
}

/// LB:window-keyboard (`window-keyboard.spec.ts` "cold terminal import /
/// deferred terminal layout preserves a newer dialog or filter
/// interaction"): Quick Open or the filter, opened while the new shell is
/// still starting, keeps the keyboard when the shell comes up.
#[gpui_kit::test]
fn a_dialog_or_filter_opened_while_the_shell_starts_keeps_the_keyboard(cx: &mut TestAppContext) {
    for destination in ["dialog", "filter"] {
        let fx = fixture(cx);
        cx.simulate_keystrokes(fx.handle, "ctrl-`");
        if destination == "filter" {
            // The panel takes the keyboard as it opens (the WebView's comes
            // later, once its module loads), so Ctrl+F there would be the
            // shell's: the user goes back to the files first.
            focus_files(cx, &fx);
        }
        cx.simulate_keystrokes(
            fx.handle,
            if destination == "dialog" {
                "ctrl-p"
            } else {
                "ctrl-f"
            },
        );
        wait_until(cx, &fx, "the first prompt", |cx| {
            painted(cx, &fx).iter().any(|l| l.starts_with("READY>"))
        });
        assert!(
            !terminal_focused(cx, &fx),
            "{destination}: the shell did not take focus"
        );
        type_keys(cx, &fx, "sub");
        if destination == "dialog" {
            let picker = fx
                .ws
                .read_with(cx, |ws, _| ws.picker())
                .expect("Quick Open");
            let labels = picker.read_with(cx, |p, _| p.item_labels());
            assert!(labels.iter().any(|l| l == "sub"), "{labels:?}");
            keys(cx, &fx, "escape");
            assert!(fx.ws.read_with(cx, |ws, _| ws.picker().is_none()));
        } else {
            let filter = fx.ws.read_with(cx, |ws, cx| {
                ws.active_pane().read(cx).state.filter().to_string()
            });
            assert_eq!(filter, "sub");
        }
        assert!(
            !painted(cx, &fx).iter().any(|l| l.contains("sub")),
            "{destination}: nothing reached the shell"
        );
    }
}

/// LB:window-keyboard ("legacy Files Sidebar binding does not steal
/// terminal chord"): a stored binding for a command this shell does not
/// have (the WebView's retired `view.focusFilesSidebar` on Alt+M T) is
/// ignored, so the chord still opens the terminal.
#[gpui_kit::test]
fn a_stored_binding_for_an_unknown_command_does_not_take_the_terminal_chord(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx);
    rebind(
        cx,
        &fx,
        &[
            ("view.focusFilesSidebar", "Alt+M T"),
            ("general.openTerminal", "Alt+M T"),
        ],
    );
    open_terminal(cx, &fx);
    assert!(visible(cx, &fx));
}

// ── Pointer input ───────────────────────────────────────────────────────────

fn input(cx: &mut TestAppContext, fx: &Fixture, event: gpui_kit::PlatformInput) {
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(event, cx);
    })
    .unwrap();
    settle(cx, fx);
}

fn mouse_down(at: Point<gpui_kit::Pixels>, clicks: usize) -> gpui_kit::PlatformInput {
    gpui_kit::MouseDownEvent {
        button: gpui_kit::MouseButton::Left,
        position: at,
        modifiers: Default::default(),
        click_count: clicks,
        first_mouse: false,
    }
    .to_platform_input()
}

fn mouse_move(at: Point<gpui_kit::Pixels>) -> gpui_kit::PlatformInput {
    gpui_kit::MouseMoveEvent {
        position: at,
        pressed_button: Some(gpui_kit::MouseButton::Left),
        modifiers: Default::default(),
    }
    .to_platform_input()
}

fn mouse_up(at: Point<gpui_kit::Pixels>, clicks: usize) -> gpui_kit::PlatformInput {
    gpui_kit::MouseUpEvent {
        button: gpui_kit::MouseButton::Left,
        position: at,
        modifiers: Default::default(),
        click_count: clicks,
    }
    .to_platform_input()
}

fn bounds(cx: &mut TestAppContext, fx: &Fixture, id: &'static str) -> Bounds<gpui_kit::Pixels> {
    cx.update_window(fx.handle, |_, w, _| w.find(id).bounds())
        .unwrap()
}

/// The screen row painting exactly `text`.
fn row_of(cx: &mut TestAppContext, fx: &Fixture, text: &str) -> usize {
    let t = terminal(cx, fx).expect("terminal");
    let screen = t.read_with(cx, |t, _| t.screen_text());
    screen
        .lines()
        .position(|l| l == text)
        .unwrap_or_else(|| panic!("no row {text:?} in {screen}"))
}

/// A point inside cell (`row`, `col`): its left quarter, or its right
/// quarter when `right`.
fn cell(
    cx: &mut TestAppContext,
    fx: &Fixture,
    row: usize,
    col: usize,
    right: bool,
) -> Point<gpui_kit::Pixels> {
    let line = cx
        .update_window(fx.handle, |_, w, _| w.find(("terminal-line", row)).bounds())
        .unwrap();
    let (cw, ch) = cx
        .update_window(fx.handle, |_, w, cx| {
            ui::terminal::TerminalPanel::cell_size(w, cx)
        })
        .unwrap();
    let x = cw * (col as f32 + if right { 0.75 } else { 0.25 });
    Point::new(line.origin.x + px(x), line.origin.y + px(ch / 2.0))
}

fn clipboard_text(cx: &mut TestAppContext) -> Option<String> {
    cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text()))
}

fn selection(cx: &mut TestAppContext, fx: &Fixture) -> Option<String> {
    terminal(cx, fx)
        .expect("terminal")
        .read_with(cx, |t, _| t.selection_text())
}

/// RM-1, `C:261efaed0` (#374): text selected with the pointer is copied by
/// Ctrl+C, which then neither interrupts the shell nor touches the files;
/// without a selection Ctrl+C is SIGINT again. A drag selects cell by cell,
/// a double click a word, a triple click the line, and typing clears the
/// selection (xterm.js `onUserInput`).
#[gpui_kit::test]
fn the_pointer_selects_shell_output_and_ctrl_c_copies_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_terminal(cx, &fx);
    run_command(cx, &fx, "echo abc-123 tail");
    let row = row_of(cx, &fx, "abc-123 tail");
    // Drag from the 'a' to the second 'c'.
    let from = cell(cx, &fx, row, 0, false);
    let to = cell(cx, &fx, row, 2, true);
    input(cx, &fx, mouse_down(from, 1));
    input(cx, &fx, mouse_move(to));
    input(cx, &fx, mouse_up(to, 1));
    assert_eq!(selection(cx, &fx).as_deref(), Some("abc"));
    assert!(terminal_focused(cx, &fx), "a press focuses the shell");
    let prompts_before = prompts(cx, &fx);
    keys(cx, &fx, &common::field_chord("ctrl-c"));
    assert_eq!(clipboard_text(cx).as_deref(), Some("abc"), "copied");
    assert_eq!(selection(cx, &fx), None, "and the selection cleared");
    // A double click selects the word; '-' belongs to it.
    let word = cell(cx, &fx, row, 4, false);
    input(cx, &fx, mouse_down(word, 1));
    input(cx, &fx, mouse_up(word, 1));
    input(cx, &fx, mouse_down(word, 2));
    input(cx, &fx, mouse_up(word, 2));
    assert_eq!(selection(cx, &fx).as_deref(), Some("abc-123"));
    keys(cx, &fx, &common::field_chord("ctrl-c"));
    assert_eq!(clipboard_text(cx).as_deref(), Some("abc-123"));
    // A triple click selects the line.
    input(cx, &fx, mouse_down(word, 3));
    input(cx, &fx, mouse_up(word, 3));
    assert_eq!(selection(cx, &fx).as_deref(), Some("abc-123 tail\n"));
    // Typing clears it.
    type_keys(cx, &fx, "echo x");
    assert_eq!(selection(cx, &fx), None, "typing clears the selection");
    // No copy reached the shell: the half-typed line is still there, and
    // Ctrl+C without a selection interrupts it.
    assert_eq!(prompts(cx, &fx), prompts_before, "no ^C ran");
    assert!(painted(cx, &fx).iter().any(|l| l.ends_with("echo x")));
    keys(cx, &fx, "ctrl-c");
    wait_until(cx, &fx, "the interrupted line", |cx| {
        prompts(cx, &fx) > prompts_before
    });
    // Nothing was copied into the folder.
    assert_eq!(fs::read_dir(&fx.root).unwrap().count(), 2);
    // The copied word pastes back into the shell.
    keys(cx, &fx, &common::field_chord("ctrl-v"));
    wait_until(cx, &fx, "the pasted word", |cx| {
        painted(cx, &fx)
            .last()
            .is_some_and(|l| l.ends_with("abc-123"))
            || painted(cx, &fx).iter().any(|l| l == "READY> abc-123")
    });
}

/// LN:terminal-resize (scrollback half): Shift+PageUp pages back through
/// the PTY's real output, never reaching the shell, and typing returns to
/// the live screen.
#[gpui_kit::test]
fn shift_page_up_pages_through_the_scrollback(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let panel = open_terminal(cx, &fx);
    run_text(cx, &fx, COUNT_TO_80, "79");
    assert!(painted(cx, &fx).iter().any(|l| l == "79"));
    keys(cx, &fx, "shift-pageup");
    let rows = painted(cx, &fx);
    assert!(!rows.iter().any(|l| l == "79"), "{rows:?}");
    assert!(
        rows.iter().any(|l| l.parse::<u32>().is_ok()),
        "earlier output shows: {rows:?}"
    );
    keys(cx, &fx, "shift-pagedown");
    assert!(painted(cx, &fx).iter().any(|l| l == "79"), "back down");
    keys(cx, &fx, "shift-pageup");
    type_keys(cx, &fx, "x");
    assert!(
        painted(cx, &fx).iter().any(|l| l == "79"),
        "typing returns to the live screen"
    );
    assert!(panel.read_with(cx, |p, _| !p.exited()));
}

/// Types `command` (any text) and Enter, and waits until `last` is painted
/// above a fresh prompt (output may scroll the earlier prompts away).
fn run_text(cx: &mut TestAppContext, fx: &Fixture, command: &str, last: &str) {
    let t = terminal(cx, fx).expect("terminal");
    t.update(cx, |t, cx| t.type_text(&format!("{command}\r"), cx));
    wait_until(cx, fx, command, |cx| {
        let rows = painted(cx, fx);
        let rows: Vec<&String> = rows.iter().filter(|l| !l.is_empty()).collect();
        rows.len() >= 2 && rows[rows.len() - 1] == "READY>" && rows[rows.len() - 2] == last
    });
}

/// Prints 0..79, one per line (`terminal-resize.spec.ts` `countTo80`).
const COUNT_TO_80: &str = "i=0; while [ $i -lt 80 ]; do echo $i; i=$((i+1)); done";

// ── Resize contract (`terminal-resize-contract.spec.ts`) ───────────────────

fn saved_height(cx: &mut TestAppContext, fx: &Fixture) -> f32 {
    fx.ws
        .read_with(cx, |_, cx| AppState::get(cx).settings.terminal_panel_height)
}

fn panel_height(cx: &mut TestAppContext, fx: &Fixture) -> f32 {
    f32::from(bounds(cx, fx, "terminal-panel").size.height)
}

fn handle_centre(cx: &mut TestAppContext, fx: &Fixture) -> Point<gpui_kit::Pixels> {
    bounds(cx, fx, "terminal-resize").center()
}

/// Moves the pressed pointer to `to` (GPUI starts a drag on the first move
/// past its threshold and reports moves from the next one).
fn pointer_to(cx: &mut TestAppContext, fx: &Fixture, to: Point<gpui_kit::Pixels>) {
    for _ in 0..2 {
        input(cx, fx, mouse_move(to));
    }
}

fn up_by(at: Point<gpui_kit::Pixels>, by: f32) -> Point<gpui_kit::Pixels> {
    Point::new(at.x, at.y - px(by))
}

fn set_zoom(cx: &mut TestAppContext, fx: &Fixture, zoom: f64) {
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom));
    settle(cx, fx);
}

/// LB:terminal-resize-contract ("terminal drag follows visual pointer at
/// 80%/150% and commits on release"): the top edge follows the pointer's
/// travel in window pixels, nothing is saved mid-drag, and the release
/// saves the travel in design pixels.
#[gpui_kit::test]
fn a_zoomed_drag_follows_the_pointer_and_commits_on_release(cx: &mut TestAppContext) {
    for zoom in [80.0, 150.0] {
        let fx = fixture(cx);
        set_zoom(cx, &fx, zoom);
        open_terminal(cx, &fx);
        let (before, initial) = (panel_height(cx, &fx), saved_height(cx, &fx));
        let at = handle_centre(cx, &fx);
        input(cx, &fx, mouse_down(at, 1));
        for travel in [30.0, 60.0] {
            pointer_to(cx, &fx, up_by(at, travel));
            let grown = panel_height(cx, &fx) - before;
            assert!(
                (grown - travel).abs() < 1.0,
                "{zoom}%: {grown} for {travel}"
            );
            assert_eq!(saved_height(cx, &fx), initial, "{zoom}%: not yet saved");
        }
        input(cx, &fx, mouse_up(up_by(at, 60.0), 1));
        let scale = (zoom / 100.0) as f32;
        assert_eq!(
            saved_height(cx, &fx),
            (initial + 60.0 / scale).round(),
            "{zoom}%: design pixels saved once"
        );
        assert!((panel_height(cx, &fx) - before - 60.0).abs() < 1.0);
    }
}

/// LB:terminal-resize-contract ("terminal blur / hide retires the drag
/// before later pointer input").
#[gpui_kit::test]
fn a_blur_or_hiding_the_panel_retires_the_drag(cx: &mut TestAppContext) {
    for retirement in ["blur", "hide"] {
        let fx = fixture(cx);
        cx.update_window(fx.handle, |_, w, _| w.activate_window())
            .unwrap();
        open_terminal(cx, &fx);
        let (before, initial) = (panel_height(cx, &fx), saved_height(cx, &fx));
        let at = handle_centre(cx, &fx);
        input(cx, &fx, mouse_down(at, 1));
        if retirement == "blur" {
            gpui_kit::VisualTestContext::from_window(fx.handle, cx).deactivate_window();
            settle(cx, &fx);
            cx.update_window(fx.handle, |_, w, _| w.activate_window())
                .unwrap();
            settle(cx, &fx);
        } else {
            keys(cx, &fx, "ctrl-`");
            assert!(!visible(cx, &fx));
        }
        pointer_to(cx, &fx, up_by(at, 60.0));
        input(cx, &fx, mouse_up(up_by(at, 60.0), 1));
        assert_eq!(saved_height(cx, &fx), initial, "{retirement}");
        if retirement == "hide" {
            keys(cx, &fx, "ctrl-`");
        }
        assert!(
            (panel_height(cx, &fx) - before).abs() < 1.0,
            "{retirement}: the panel kept its height"
        );
        let panel = terminal(cx, &fx).expect("terminal");
        assert!(
            !panel.read_with(cx, |p, cx| p.is_resizing(cx)),
            "{retirement}: no gesture is left holding the panel"
        );
    }
}

/// LB:terminal-resize-contract ("a window resize or zoom change ends the
/// drag where it was"): the draft is saved, and later input of that
/// pointer moves nothing.
#[gpui_kit::test]
fn a_window_resize_or_zoom_change_ends_the_drag_where_it_was(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_terminal(cx, &fx);
    let initial = saved_height(cx, &fx);
    let at = handle_centre(cx, &fx);
    input(cx, &fx, mouse_down(at, 1));
    pointer_to(cx, &fx, up_by(at, 30.0));
    gpui_kit::VisualTestContext::from_window(fx.handle, cx)
        .simulate_resize(size(px(1150.), px(780.)));
    settle(cx, &fx);
    assert_eq!(
        saved_height(cx, &fx),
        initial + 30.0,
        "a resize saves the draft"
    );
    pointer_to(cx, &fx, up_by(at, 80.0));
    input(cx, &fx, mouse_up(up_by(at, 80.0), 1));
    assert_eq!(
        saved_height(cx, &fx),
        initial + 30.0,
        "and ignores later input"
    );

    let at = handle_centre(cx, &fx);
    input(cx, &fx, mouse_down(at, 1));
    pointer_to(cx, &fx, up_by(at, 20.0));
    set_zoom(cx, &fx, 150.0);
    assert_eq!(
        saved_height(cx, &fx),
        initial + 50.0,
        "a zoom change saves the draft"
    );
    pointer_to(cx, &fx, up_by(at, 80.0));
    input(cx, &fx, mouse_up(up_by(at, 80.0), 1));
    assert_eq!(saved_height(cx, &fx), initial + 50.0);
    assert!((panel_height(cx, &fx) - (initial + 50.0) * 1.5).abs() < 2.0);
}

/// LB:terminal-resize-contract ("external terminal height replaces an
/// active draft without stale pointer overwrite").
#[gpui_kit::test]
fn a_height_set_elsewhere_replaces_an_active_draft(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_terminal(cx, &fx);
    let at = handle_centre(cx, &fx);
    input(cx, &fx, mouse_down(at, 1));
    pointer_to(cx, &fx, up_by(at, 10.0));
    cx.update(|cx| AppState::update_settings(cx, |s| s.terminal_panel_height = 320.0));
    settle(cx, &fx);
    assert!((panel_height(cx, &fx) - 320.0).abs() < 1.0);
    pointer_to(cx, &fx, up_by(at, 30.0));
    input(cx, &fx, mouse_up(up_by(at, 30.0), 1));
    assert_eq!(saved_height(cx, &fx), 320.0);
    assert!((panel_height(cx, &fx) - 320.0).abs() < 1.0);
}

fn focus_separator(cx: &mut TestAppContext, fx: &Fixture) {
    let t = terminal(cx, fx).expect("terminal");
    cx.update_window(fx.handle, |_, w, cx| {
        t.update(cx, |t, cx| t.focus_separator(w, cx))
    })
    .unwrap();
    settle(cx, fx);
}

/// LB:terminal-resize-contract ("terminal separator supports bounded
/// vertical keyboard resizing"): Up grows 10px and is saved at once,
/// Home and End jump to 96 and 800; the keys never reach the files or
/// the shell.
#[gpui_kit::test]
fn the_separator_steps_with_the_arrows_and_jumps_to_the_bounds(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_terminal(cx, &fx);
    let (before, initial) = (panel_height(cx, &fx), saved_height(cx, &fx));
    let path = pane_path(cx, &fx);
    focus_separator(cx, &fx);
    keys(cx, &fx, "up");
    assert_eq!(saved_height(cx, &fx), initial + 10.0);
    assert!((panel_height(cx, &fx) - before - 10.0).abs() < 1.0);
    keys(cx, &fx, "down");
    assert_eq!(saved_height(cx, &fx), initial);
    keys(cx, &fx, "home");
    assert_eq!(saved_height(cx, &fx), 96.0);
    keys(cx, &fx, "end");
    assert_eq!(saved_height(cx, &fx), 800.0);
    keys(cx, &fx, "end");
    assert_eq!(saved_height(cx, &fx), 800.0, "bounded");
    assert_eq!(pane_path(cx, &fx), path);
    assert!(!painted(cx, &fx).iter().any(|l| l.contains("[A")));
}

/// LB:terminal-resize-contract ("disabling Terminal unmounts and releases
/// a live drag" / "... after a published drag preserves the size without
/// re-enabling the feature").
#[gpui_kit::test]
fn turning_the_terminal_off_mid_drag_keeps_what_was_published(cx: &mut TestAppContext) {
    for travel in [0.0_f32, 30.0] {
        let fx = fixture(cx);
        open_terminal(cx, &fx);
        let initial = saved_height(cx, &fx);
        let at = handle_centre(cx, &fx);
        input(cx, &fx, mouse_down(at, 1));
        if travel > 0.0 {
            pointer_to(cx, &fx, up_by(at, travel));
        }
        cx.update(|cx| AppState::update_settings(cx, |s| s.enable_terminal = false));
        settle(cx, &fx);
        assert!(!visible(cx, &fx));
        pointer_to(cx, &fx, up_by(at, 90.0));
        input(cx, &fx, mouse_up(up_by(at, 90.0), 1));
        assert_eq!(saved_height(cx, &fx), initial + travel, "travel {travel}");
        let enabled = fx
            .ws
            .read_with(cx, |_, cx| AppState::get(cx).settings.enable_terminal);
        assert!(!enabled, "the feature stays off");
    }
}

/// LN:terminal-resize (`e2e-tauri/specs/terminal-resize.spec.ts`): at
/// 150% zoom, with real PTY scrollback on screen, a drag stays continuous
/// (30px of travel is a 20px draft, 60px saves 40px and grows the panel
/// 60 window pixels), the separator's Up then adds 10px (15 on screen),
/// and the shell runs commands at the new size.
#[gpui_kit::test]
fn a_zoomed_drag_over_scrollback_and_a_keyboard_step_leave_a_usable_shell(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    set_zoom(cx, &fx, 150.0);
    let panel = open_terminal(cx, &fx);
    run_text(cx, &fx, COUNT_TO_80, "79");
    keys(cx, &fx, "shift-pageup");
    assert!(!painted(cx, &fx).iter().any(|l| l == "79"));
    let initial = saved_height(cx, &fx);
    let before = panel_height(cx, &fx);
    let at = handle_centre(cx, &fx);
    input(cx, &fx, mouse_down(at, 1));
    pointer_to(cx, &fx, up_by(at, 30.0));
    assert_eq!(panel.read_with(cx, |p, cx| p.height(cx)), initial + 20.0);
    pointer_to(cx, &fx, up_by(at, 60.0));
    input(cx, &fx, mouse_up(up_by(at, 60.0), 1));
    assert_eq!(saved_height(cx, &fx), initial + 40.0);
    assert!((panel_height(cx, &fx) - before - 60.0).abs() < 1.0);
    focus_separator(cx, &fx);
    keys(cx, &fx, "up");
    assert_eq!(saved_height(cx, &fx), initial + 50.0);
    assert!((panel_height(cx, &fx) - before - 75.0).abs() < 1.0);
    // Back to the shell: it runs commands and sees the grid's size.
    cx.update_window(fx.handle, |_, w, cx| {
        panel.update(cx, |p, cx| p.focus(w, cx))
    })
    .unwrap();
    run_command(cx, &fx, "echo resizeproof");
    assert!(painted(cx, &fx).iter().any(|l| l == "resizeproof"));
    let grid = panel.read_with(cx, |p, _| p.grid_size());
    run_command(cx, &fx, "stty size");
    let want = format!("{} {}", grid.rows, grid.cols);
    assert!(
        painted(cx, &fx).contains(&want),
        "{want}: {:?}",
        painted(cx, &fx)
    );
}

// ── External terminal, drops, line editing, queued cds ─────────────────────

type TerminalLog = Rc<std::cell::RefCell<Vec<(String, Option<String>)>>>;

fn toasts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    fx.ws.read_with(cx, |ws, _| {
        ws.toasts().into_iter().map(|(_, m)| m).collect()
    })
}

/// RM-3, #237 (`general.openTerminal`): with the integrated terminal off,
/// Ctrl+` opens the user's terminal app in the active pane's folder and
/// shows no panel; a launch failure toasts; Toggle Terminal is unavailable
/// (`when: enableTerminal`) and does nothing.
#[gpui_kit::test]
fn terminal_here_with_the_panel_off_opens_the_terminal_app(cx: &mut TestAppContext) {
    let asked: TerminalLog = Rc::default();
    let log = asked.clone();
    let fx = fixture_with(cx, move |state| {
        state.settings.enable_terminal = false;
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
    let sub = s(&fx.root.join("sub"));
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&sub, cx));
    settle(cx, &fx);
    focus_files(cx, &fx);
    keys(cx, &fx, "ctrl-`");
    assert_eq!(
        asked.borrow().as_slice(),
        [(sub.clone(), Some("kitty".into()))]
    );
    assert!(!visible(cx, &fx), "no integrated panel");
    assert!(terminal(cx, &fx).is_none(), "and no shell was spawned");
    cx.dispatch_action(fx.handle, Run::keys(CommandId::ToggleTerminal));
    settle(cx, &fx);
    assert_eq!(asked.borrow().len(), 1, "Toggle Terminal is unavailable");
    assert!(!visible(cx, &fx));
    cx.update(|cx| AppState::update_settings(cx, |s| s.terminal_app = "broken".into()));
    keys(cx, &fx, "ctrl-`");
    assert_eq!(asked.borrow().len(), 2);
    assert!(
        toasts(cx, &fx).contains(&"Open terminal failed: No terminal emulator found".to_string()),
        "{:?}",
        toasts(cx, &fx)
    );
    // Turned on, the same chord opens the panel instead.
    cx.update(|cx| AppState::update_settings(cx, |s| s.enable_terminal = true));
    settle(cx, &fx);
    open_terminal(cx, &fx);
    assert_eq!(asked.borrow().len(), 2, "the app is not launched again");
}

fn named_bounds(cx: &mut TestAppContext, fx: &Fixture, id: String) -> Bounds<gpui_kit::Pixels> {
    let id = gpui_kit::ElementId::from(SharedString::from(id));
    cx.update_window(fx.handle, |_, w, _| w.find(id).bounds())
        .unwrap()
}

fn root_names(fx: &Fixture) -> Vec<std::ffi::OsString> {
    let mut names: Vec<std::ffi::OsString> = fs::read_dir(&fx.root)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names.sort();
    names
}

/// RM-4 (`TerminalPanel.svelte` drop zone, `use-pointer-drag`'s terminal
/// target, `use-native-drop-*`): a row dragged onto the terminal types its
/// quoted path at the prompt without running it, focuses the shell and
/// moves nothing; an OS drop does the same; the grid keeps its size while
/// a drag is over it.
#[gpui_kit::test]
fn dropping_files_on_the_terminal_types_their_quoted_paths(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    open_terminal(cx, &fx);
    type_keys(cx, &fx, "cat ");
    focus_files(cx, &fx);
    let before = root_names(&fx);
    let file = fx.root.join("it's here.txt");
    let from = named_bounds(cx, &fx, format!("entry-{}", s(&file))).center();
    let grid = bounds(cx, &fx, "terminal-grid");
    cx.update_window(fx.handle, |_, w, cx| w.drag(from, grid.center(), cx))
        .unwrap();
    settle(cx, &fx);
    let quoted = format!("READY> cat '{}/it'\\''s here.txt'", fx.root.display());
    wait_until(cx, &fx, "the dropped path", |cx| {
        painted(cx, &fx).contains(&quoted)
    });
    assert!(terminal_focused(cx, &fx), "the drop focuses the shell");
    assert_eq!(
        root_names(&fx),
        before,
        "a drop on the terminal moves nothing"
    );
    run_text(cx, &fx, "", "hello-from-file");

    // An OS drop (a file manager's paths).
    let outside = tempfile::tempdir().unwrap();
    let ext = explorer_gpui::domain::wire::canonicalize(outside.path())
        .unwrap()
        .join("ext.txt");
    fs::write(&ext, "from-outside\n").unwrap();
    type_keys(cx, &fx, "cat ");
    focus_files(cx, &fx);
    let over = grid.center();
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_event(gpui_kit::FileDropEvent::Entered {
        position: over,
        paths: gpui_kit::ExternalPaths([ext.clone()].into_iter().collect()),
    });
    vcx.simulate_event(gpui_kit::FileDropEvent::Pending { position: over });
    settle(cx, &fx);
    assert_eq!(
        bounds(cx, &fx, "terminal-grid"),
        grid,
        "drag-over keeps the grid"
    );
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_event(gpui_kit::FileDropEvent::Submit { position: over });
    settle(cx, &fx);
    assert!(terminal_focused(cx, &fx));
    run_text(cx, &fx, "", "from-outside");
    assert_eq!(root_names(&fx), before, "nothing copied into the folder");
    assert!(ext.exists(), "nor moved away");
}

/// `C:044673a8f` (#154) and the queued-cd toast (`terminal-cwd-sync.ts`):
/// a pane change while the shell runs a command waits for it, telling the
/// user once; the cd runs when the command ends. A shell that dies while a
/// cd waits stops the poll instead of polling a gone terminal.
/// `wait_until` with the scheduler's clock following real time, so the
/// panel's queue poll (a scheduler timer) ticks while the shell works.
fn wait_ticking(
    cx: &mut TestAppContext,
    fx: &Fixture,
    what: &str,
    mut done: impl FnMut(&mut TestAppContext) -> bool,
) {
    let mut last = Instant::now();
    wait_until(cx, fx, what, |cx| {
        let now = Instant::now();
        cx.executor().advance_clock(now - last);
        last = now;
        done(cx)
    });
}

#[gpui_kit::test]
fn a_cd_behind_a_busy_command_waits_and_a_dead_shell_ends_the_wait(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let panel = open_terminal(cx, &fx);
    // Each notice the panel raises (a toast replaces one of its kind, so
    // the toast list alone cannot tell one notice from two).
    let notices = Rc::new(std::cell::Cell::new(0));
    let seen = notices.clone();
    let _sub = cx.update(|cx| {
        cx.subscribe(&panel, move |_, e: &ui::terminal::TerminalEvent, _| {
            if matches!(e, ui::terminal::TerminalEvent::CdQueued) {
                seen.set(seen.get() + 1);
            }
        })
    });
    panel.update(cx, |p, cx| p.type_text("sleep 2\r", cx));
    // Busy once the shell has handed the PTY to `sleep`.
    std::thread::sleep(Duration::from_millis(300));
    let sub = s(&fx.root.join("sub"));
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&sub, cx));
    wait_until(cx, &fx, "the queued cd", |cx| {
        panel.read_with(cx, |p, _| p.cd_queued())
    });
    let told = |cx: &mut TestAppContext| {
        toasts(cx, &fx)
            .iter()
            .filter(|m| *m == ui::terminal::CD_QUEUED)
            .count()
    };
    assert_eq!(told(cx), 1, "{:?}", toasts(cx, &fx));
    // Moving on while it still waits retargets the wait without telling
    // the user again.
    let root = s(&fx.root);
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&root, cx));
    settle(cx, &fx);
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&sub, cx));
    settle(cx, &fx);
    assert_eq!(told(cx), 1, "{:?}", toasts(cx, &fx));
    assert_eq!(notices.get(), 1, "one notice per wait");
    wait_ticking(cx, &fx, "the cd after the command", |cx| {
        !panel.read_with(cx, |p, _| p.cd_queued())
    });
    run_command(cx, &fx, "pwd");
    assert!(painted(cx, &fx).contains(&sub), "{:?}", painted(cx, &fx));
    assert_eq!(told(cx), 1, "told once per wait");

    // The shell dies while a cd waits.
    panel.update(cx, |p, cx| p.type_text("sleep 1; exit\r", cx));
    std::thread::sleep(Duration::from_millis(300));
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&root, cx));
    wait_until(cx, &fx, "the second queued cd", |cx| {
        panel.read_with(cx, |p, _| p.cd_queued())
    });
    wait_ticking(cx, &fx, "the shell to exit", |cx| {
        panel.read_with(cx, |p, _| p.exited())
    });
    wait_ticking(cx, &fx, "the poll to stop", |cx| {
        !panel.read_with(cx, |p, _| p.cd_queued())
    });
}

fn line_shortcut(cx: &mut TestAppContext, fx: &Fixture, action: &str) -> Option<String> {
    fx.ws.read_with(cx, |_, cx| {
        AppState::get(cx)
            .settings
            .terminal_shortcuts
            .get(action)
            .cloned()
    })
}

fn click_named(cx: &mut TestAppContext, fx: &Fixture, id: String) {
    let id = gpui_kit::ElementId::from(SharedString::from(id));
    // A row below the scrolled Settings body is scrolled into view first.
    let shift = cx
        .update_window(fx.handle, |_, w, _| {
            let body = w.find_all("settings-body").first().map(|b| b.bounds())?;
            let row = w.try_find(id.clone())?.bounds();
            (row.bottom() > body.bottom()).then(|| -(row.bottom() - body.bottom() + px(16.)))
        })
        .unwrap();
    if let Some(dy) = shift {
        cx.update_window(fx.handle, |_, w, cx| {
            w.scroll(
                "settings-body",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), dy)),
                cx,
            )
        })
        .unwrap();
        settle(cx, fx);
    }
    cx.update_window(fx.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    settle(cx, fx);
}

fn texts_in(cx: &mut TestAppContext, fx: &Fixture, id: String) -> Vec<String> {
    let want = gpui_kit::ElementId::from(SharedString::from(id));
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

fn settings_open(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    fx.ws.read_with(cx, |ws, _| {
        matches!(ws.overlay(), Some(ui::workspace::Overlay::Settings(_)))
    })
}

/// RM-2 (#375, #404, `TerminalShortcutSettings.svelte`): Settings' Terminal
/// section records a line-editing binding from the next key press, even an
/// app chord such as Ctrl+P (which opens nothing meanwhile); Escape cancels
/// without closing Settings; Backspace alone clears to "unbound"; the reset
/// removes the user's entry; a blur cancels; and a bound key sends the
/// action's readline sequence to the shell.
#[gpui_kit::test]
fn line_editing_shortcuts_record_clear_reset_and_reach_the_shell(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    open_terminal(cx, &fx);
    focus_files(cx, &fx);
    cx.dispatch_action(fx.handle, Run::keys(CommandId::OpenSettings));
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| w.input("line editing", cx))
        .unwrap();
    settle(cx, &fx);
    let button = "terminal-shortcut-deleteWordBackward".to_string();
    let record = |cx: &mut TestAppContext| click_named(cx, &fx, button.clone());
    assert_eq!(texts_in(cx, &fx, button.clone()), ["unbound"]);

    // A plain key is recorded, not typed into the focused search.
    record(cx);
    keys(cx, &fx, "x");
    assert_eq!(
        line_shortcut(cx, &fx, "deleteWordBackward").as_deref(),
        Some("X")
    );
    assert_eq!(
        texts_in(cx, &fx, button.clone()),
        ["X"],
        "the row is still listed"
    );

    record(cx);
    assert_eq!(texts_in(cx, &fx, button.clone()), ["Press keys\u{2026}"]);
    keys(cx, &fx, "ctrl-p");
    assert_eq!(
        line_shortcut(cx, &fx, "deleteWordBackward").as_deref(),
        Some("Ctrl+P")
    );
    assert!(settings_open(cx, &fx), "the chord was recorded, not run");
    assert!(
        fx.ws.read_with(cx, |ws, _| ws.picker().is_none()),
        "no Quick Open"
    );

    record(cx);
    keys(cx, &fx, "escape");
    assert!(settings_open(cx, &fx), "Escape cancels the recording only");
    assert_eq!(
        line_shortcut(cx, &fx, "deleteWordBackward").as_deref(),
        Some("Ctrl+P")
    );
    assert_ne!(texts_in(cx, &fx, button.clone()), ["Press keys\u{2026}"]);

    record(cx);
    keys(cx, &fx, "backspace");
    assert_eq!(
        line_shortcut(cx, &fx, "deleteWordBackward").as_deref(),
        Some("")
    );
    assert_eq!(texts_in(cx, &fx, button.clone()), ["unbound"]);

    click_named(cx, &fx, "terminal-shortcut-reset-deleteWordBackward".into());
    assert_eq!(line_shortcut(cx, &fx, "deleteWordBackward"), None);

    record(cx);
    gpui_kit::VisualTestContext::from_window(fx.handle, cx).deactivate_window();
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    settle(cx, &fx);
    keys(cx, &fx, "ctrl-y");
    assert_eq!(
        line_shortcut(cx, &fx, "deleteWordBackward"),
        None,
        "a blur cancels"
    );

    record(cx);
    keys(cx, &fx, "ctrl-y");
    assert_eq!(
        line_shortcut(cx, &fx, "deleteWordBackward").as_deref(),
        Some("Ctrl+Y")
    );
    // Escape clears the search, then closes Settings.
    keys(cx, &fx, "escape escape");
    assert!(!settings_open(cx, &fx));

    // Ctrl+Y is readline's yank (nothing to yank here); bound, it deletes
    // the word before the cursor.
    let t = terminal(cx, &fx).expect("terminal");
    cx.update_window(fx.handle, |_, w, cx| t.update(cx, |t, cx| t.focus(w, cx)))
        .unwrap();
    type_keys(cx, &fx, "echo keep drop");
    keys(cx, &fx, "ctrl-y");
    run_text(cx, &fx, "", "keep");
}

/// TM review round 2, H2: a key pressed while an OS drag is over the
/// window (after typing before it, too) leaves the drop landing. FileDrop
/// events must put the window back in mouse modality themselves, Submit
/// included: nothing else moves between that key and the release.
#[gpui_kit::test]
fn an_os_drop_with_a_key_pressed_mid_drag_lands(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let outside = tempfile::tempdir().unwrap();
    let a = explorer_gpui::domain::wire::canonicalize(outside.path())
        .unwrap()
        .join("mid.txt");
    fs::write(&a, "mid").unwrap();
    focus_files(cx, &fx);
    type_keys(cx, &fx, "s");
    let pane = named_bounds(cx, &fx, "pane-1".into());
    let at = Point::new(pane.center().x, pane.bottom() - px(20.));
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_event(gpui_kit::FileDropEvent::Entered {
        position: at,
        paths: gpui_kit::ExternalPaths([a.clone()].into_iter().collect()),
    });
    vcx.simulate_event(gpui_kit::FileDropEvent::Pending { position: at });
    keys(cx, &fx, "down");
    let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_event(gpui_kit::FileDropEvent::Submit { position: at });
    settle(cx, &fx);
    wait_until(cx, &fx, "the copy into the folder", |_| {
        fx.root.join("mid.txt").exists()
    });
}

/// TM review H2: an OS file drop right after a key press lands. GPUI
/// leaves the window in keyboard modality for file-drop events, and hit
/// tests then report nothing hovered, so the drop reached no target
/// (`ui::os_drop`). The platform's own sequence (Entered, Pending,
/// Submit) after typing, on every OS drop surface: the list background,
/// a folder row and the terminal.
#[gpui_kit::test]
fn an_os_drop_after_a_key_press_lands_on_every_drop_surface(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let outside = tempfile::tempdir().unwrap();
    let outside = explorer_gpui::domain::wire::canonicalize(outside.path()).unwrap();
    let os_drop = |cx: &mut TestAppContext, at: Point<gpui_kit::Pixels>, file: &Path| {
        let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
        vcx.simulate_event(gpui_kit::FileDropEvent::Entered {
            position: at,
            paths: gpui_kit::ExternalPaths([file.to_path_buf()].into_iter().collect()),
        });
        vcx.simulate_event(gpui_kit::FileDropEvent::Pending { position: at });
        vcx.simulate_event(gpui_kit::FileDropEvent::Submit { position: at });
        settle(cx, &fx);
    };
    // The list background, after typing in the files (type-ahead).
    let a = outside.join("a.txt");
    fs::write(&a, "a").unwrap();
    focus_files(cx, &fx);
    type_keys(cx, &fx, "s");
    let pane = named_bounds(cx, &fx, "pane-1".into());
    os_drop(cx, Point::new(pane.center().x, pane.bottom() - px(20.)), &a);
    wait_until(cx, &fx, "the copy into the folder", |_| {
        fx.root.join("a.txt").exists()
    });
    // A folder row.
    let b = outside.join("b.txt");
    fs::write(&b, "b").unwrap();
    keys(cx, &fx, "escape");
    let sub = named_bounds(cx, &fx, format!("entry-{}", s(&fx.root.join("sub")))).center();
    os_drop(cx, sub, &b);
    wait_until(cx, &fx, "the copy into sub", |_| {
        fx.root.join("sub").join("b.txt").exists()
    });
    // The terminal, after typing in the shell.
    open_terminal(cx, &fx);
    type_keys(cx, &fx, "cat ");
    let c = outside.join("c.txt");
    fs::write(&c, "from-c\n").unwrap();
    let grid = bounds(cx, &fx, "terminal-grid");
    os_drop(cx, grid.center(), &c);
    assert!(terminal_focused(cx, &fx));
    run_text(cx, &fx, "", "from-c");
    assert!(
        !fx.root.join("c.txt").exists(),
        "the terminal copies nothing"
    );
}

/// Layout invariants for the panel this batch changed (selection runs, the
/// drop outline, the focusable separator): every painted line lies inside
/// the grid, one under the other, with its text inside it, at 100% and
/// 150% and while a selection is shown.
#[gpui_kit::test]
fn the_terminal_lines_stay_inside_the_grid(cx: &mut TestAppContext) {
    use common::layout::{self, Axis, Rect, Role};
    let fx = fixture(cx);
    for zoom in [100.0, 150.0] {
        set_zoom(cx, &fx, zoom);
        if terminal(cx, &fx).is_none() {
            open_terminal(cx, &fx);
        }
        run_text(cx, &fx, "printf 'alpha beta\\ngamma\\n'", "gamma");
        let row = row_of(cx, &fx, "alpha beta");
        let at = cell(cx, &fx, row, 0, false);
        input(cx, &fx, mouse_down(at, 2));
        input(cx, &fx, mouse_up(at, 2));
        assert_eq!(selection(cx, &fx).as_deref(), Some("alpha"));
        let grid = bounds(cx, &fx, "terminal-grid");
        let surface = cx
            .update_window(fx.handle, |_, w, _| {
                layout::collect(
                    w,
                    "terminal-grid",
                    &["terminal-grid"],
                    Rect::of(grid),
                    Axis::Y,
                    |id| id.starts_with("terminal-line").then_some(Role::Item),
                )
            })
            .unwrap();
        assert!(surface.nodes.len() >= 5, "{}", surface.nodes.len());
        layout::assert_clean(&surface, &format!("terminal grid at {zoom}%"));
        let panel = bounds(cx, &fx, "terminal-panel");
        let outline = named_bounds(cx, &fx, "terminal-drop-outline".into());
        // The outline (CSS `box-shadow: inset`) fills the padding box: the
        // whole panel inside its top rule.
        let rule = px(zoom as f32 / 100.0 + 0.5);
        assert!(
            outline.left() == panel.left()
                && outline.right() == panel.right()
                && outline.bottom() == panel.bottom()
                && outline.top() >= panel.top()
                && outline.top() - panel.top() <= rule,
            "{zoom}%: the drop outline covers the panel: {outline:?} in {panel:?}"
        );
    }
}

// ── Mouse reporting (TM review M2) ─────────────────────────────────────────

/// Types `command` and waits until `marker` is painted on a row of its own.
fn start_program(cx: &mut TestAppContext, fx: &Fixture, command: &str, marker: &str) {
    let t = terminal(cx, fx).expect("terminal");
    t.update(cx, |t, cx| t.type_text(&format!("{command}\r"), cx));
    wait_until(cx, fx, marker, |cx| {
        painted(cx, fx).iter().any(|l| l == marker)
    });
}

fn shifted() -> gpui_kit::Modifiers {
    gpui_kit::Modifiers {
        shift: true,
        ..Default::default()
    }
}

/// xterm.js `CoreMouseService`: an application that enables mouse tracking
/// (1000) with SGR reports (1006) hears a click as press and release at its
/// 1-based cell, and no selection starts; Shift-drag still selects and
/// sends nothing. The program reads the bytes raw from a real PTY.
#[gpui_kit::test]
fn an_application_tracking_the_mouse_hears_clicks_and_shift_drag_selects(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_terminal(cx, &fx);
    start_program(
        cx,
        &fx,
        "stty -icanon -echo min 1; printf '\\033[?1000h\\033[?1006hARMED\\n'; \
         x=$(dd bs=1 count=18 2>/dev/null | cat -v); \
         printf '\\033[?1000l\\033[?1006l'; stty sane; echo \"got $x\"",
        "ARMED",
    );
    let row = row_of(cx, &fx, "ARMED");
    // Shift-drag over ARMED selects it, and the program hears nothing (its
    // first bytes below are the click's). Off macOS only: there Shift does
    // not force selection (xterm.js `macOptionClickForcesSelection` is off).
    if !cfg!(target_os = "macos") {
        let (from, to) = (cell(cx, &fx, row, 0, false), cell(cx, &fx, row, 4, true));
        let shift_down = gpui_kit::MouseDownEvent {
            button: gpui_kit::MouseButton::Left,
            position: from,
            modifiers: shifted(),
            click_count: 1,
            first_mouse: false,
        };
        input(cx, &fx, shift_down.to_platform_input());
        for _ in 0..2 {
            let drag = gpui_kit::MouseMoveEvent {
                position: to,
                pressed_button: Some(gpui_kit::MouseButton::Left),
                modifiers: shifted(),
            };
            input(cx, &fx, drag.to_platform_input());
        }
        input(cx, &fx, mouse_up(to, 1));
        assert_eq!(selection(cx, &fx).as_deref(), Some("ARMED"));
    }
    // A click on row 0, column 2: SGR press and release at 3;1, and the
    // click selects nothing.
    let at = cell(cx, &fx, 0, 2, false);
    input(cx, &fx, mouse_down(at, 1));
    input(cx, &fx, mouse_up(at, 1));
    assert_eq!(selection(cx, &fx), None, "the press went to the program");
    wait_until(cx, &fx, "the reported click", |cx| {
        painted(cx, &fx)
            .iter()
            .any(|l| l == "got ^[[<0;3;1M^[[<0;3;1m")
    });
}

/// xterm.js's wheel in the alternate screen (vim, less, tmux without mouse
/// tracking): one arrow key per wheel event, not the scrollback, even with
/// DECSET 1007 off (xterm.js 6 never reads it).
#[gpui_kit::test]
fn the_wheel_in_the_alternate_screen_sends_arrow_keys(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_terminal(cx, &fx);
    start_program(
        cx,
        &fx,
        "stty -icanon -echo min 1; printf '\\033[?1049h\\033[?1007lALT\\n'; \
         x=$(dd bs=1 count=6 2>/dev/null | cat -v); \
         printf '\\033[?1049l'; stty sane; echo \"got $x\"",
        "ALT",
    );
    let grid = bounds(cx, &fx, "terminal-grid");
    for _ in 0..2 {
        let up = gpui_kit::ScrollEvent {
            position: grid.center(),
            delta: gpui_kit::ScrollDelta::Lines(Point::new(0.0, 1.0)),
            modifiers: Default::default(),
            touch_phase: gpui_kit::TouchPhase::Moved,
            source: Default::default(),
        };
        input(cx, &fx, up.to_platform_input());
    }
    wait_until(cx, &fx, "two arrow keys", |cx| {
        painted(cx, &fx).iter().any(|l| l == "got ^[[A^[[A")
    });
}

/// TM review L1: a wide character (CJK, emoji) paints across exactly two
/// cells and the columns after it stay on the grid, so the pointer's cell
/// is the painted one: a drag from 中 to b selects "中文b".
#[gpui_kit::test]
fn wide_characters_paint_two_cells_and_select_by_cell(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_terminal(cx, &fx);
    // a=0, 中=1-2, 文=3-4, b=5, 😀=6-7, c=8
    run_text(
        cx,
        &fx,
        "printf 'a\\344\\270\\255\\346\\226\\207b\\360\\237\\230\\200c\\n'",
        "a中文b😀c",
    );
    let row = row_of(cx, &fx, "a中文b😀c");
    let line = cx
        .update_window(fx.handle, |_, w, _| w.find(("terminal-line", row)).bounds())
        .unwrap();
    let (cw, _) = cx
        .update_window(fx.handle, |_, w, cx| {
            ui::terminal::TerminalPanel::cell_size(w, cx)
        })
        .unwrap();
    // Each wide character paints in a two-cell box at its column.
    for col in [1, 3, 6] {
        let id = format!("terminal-wide-{row}-{col}");
        let run = named_bounds(cx, &fx, id.clone());
        let x = f32::from(run.origin.x - line.origin.x);
        assert!(
            (x - cw * col as f32).abs() < 0.5,
            "{id} starts at {x}, not column {col}"
        );
        let width = f32::from(run.size.width);
        assert!(
            (width - cw * 2.0).abs() < 0.5,
            "{id} is {width} wide, not 2 cells"
        );
    }
    let from = cell(cx, &fx, row, 1, false);
    input(cx, &fx, mouse_down(from, 1));
    let to = cell(cx, &fx, row, 5, true);
    for _ in 0..2 {
        input(cx, &fx, mouse_move(to));
    }
    input(cx, &fx, mouse_up(to, 1));
    assert_eq!(selection(cx, &fx).as_deref(), Some("中文b"));
}

/// TM review L4 (xterm.js `hasSelection`): a drag over blank cells is a
/// selection, so Ctrl+C copies it (empty text) and clears it rather than
/// interrupting the line being typed.
#[gpui_kit::test]
fn ctrl_c_on_a_blank_selection_copies_it_and_keeps_the_line(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_terminal(cx, &fx);
    let t = terminal(cx, &fx).expect("terminal");
    t.update(cx, |t, cx| t.type_text("echo kept", cx));
    wait_until(cx, &fx, "the typed line", |cx| {
        painted(cx, &fx).iter().any(|l| l == "READY> echo kept")
    });
    cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("before".into())));
    let last = t.read_with(cx, |t, _| t.grid_size().rows as usize) - 1;
    let from = cell(cx, &fx, last, 2, false);
    let to = cell(cx, &fx, last, 8, true);
    input(cx, &fx, mouse_down(from, 1));
    for _ in 0..2 {
        input(cx, &fx, mouse_move(to));
    }
    input(cx, &fx, mouse_up(to, 1));
    keys(cx, &fx, &common::field_chord("ctrl-c"));
    assert_ne!(clipboard_text(cx).as_deref(), Some("before"), "copied");
    assert_eq!(selection(cx, &fx), None, "cleared");
    run_text(cx, &fx, "", "kept");
}

/// TM review round 2: an application that enables focus reporting (DECSET
/// 1004: vim's FocusGained autoread, tmux `focus-events`) hears `ESC [ O`
/// when the terminal loses the keyboard (to the files, or with its window)
/// and `ESC [ I` when it gets it back (xterm.js `CoreBrowserTerminal`'s
/// textarea focus and blur).
#[gpui_kit::test]
fn focus_reporting_tells_the_application_of_focus_and_blur(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    open_terminal(cx, &fx);
    start_program(
        cx,
        &fx,
        "stty -icanon -echo min 1; printf '\\033[?1004hARMED\\n'; \
         x=$(dd bs=1 count=12 2>/dev/null | cat -v); \
         printf '\\033[?1004l'; stty sane; echo \"got $x\"",
        "ARMED",
    );
    focus_files(cx, &fx);
    assert!(!terminal_focused(cx, &fx));
    let t = terminal(cx, &fx).expect("terminal");
    cx.update_window(fx.handle, |_, w, cx| {
        let focus = t.read(cx).focus_handle().clone();
        focus.focus(w, cx);
    })
    .unwrap();
    settle(cx, &fx);
    assert!(terminal_focused(cx, &fx));
    gpui_kit::VisualTestContext::from_window(fx.handle, cx).deactivate_window();
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    settle(cx, &fx);
    wait_until(cx, &fx, "blur, focus, window out and back reported", |cx| {
        painted(cx, &fx).iter().any(|l| l == "got ^[[O^[[I^[[O^[[I")
    });
}

/// TM review round 2 (xterm.js listens on the document while a reported
/// button is held): a drag in an application that tracks drags (1002)
/// keeps reporting when the pointer leaves the grid, clamped to the edge
/// cell, and the release outside is reported too.
#[gpui_kit::test]
fn a_reported_drag_follows_the_pointer_out_of_the_grid(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_terminal(cx, &fx);
    // Press 0;3;2M (9 bytes), move 32;6;1M (10), release 0;6;1m (9).
    start_program(
        cx,
        &fx,
        "stty -icanon -echo min 1; printf '\\033[?1002h\\033[?1006hARMED\\n'; \
         x=$(dd bs=1 count=28 2>/dev/null | cat -v); \
         printf '\\033[?1002l\\033[?1006l'; stty sane; echo \"got $x\"",
        "ARMED",
    );
    let grid = bounds(cx, &fx, "terminal-grid");
    let at = cell(cx, &fx, 1, 2, false);
    // Over the files, above the grid, in column 5's x.
    let out = Point::new(cell(cx, &fx, 0, 5, false).x, grid.origin.y - px(40.));
    input(cx, &fx, mouse_down(at, 1));
    input(cx, &fx, mouse_move(out));
    input(cx, &fx, mouse_up(out, 1));
    wait_until(cx, &fx, "the drag and release outside", |cx| {
        painted(cx, &fx)
            .iter()
            .any(|l| l == "got ^[[<0;3;2M^[[<32;6;1M^[[<0;6;1m")
    });
}

/// TM review round 2, item 6: the window-wide listeners hear a move that
/// arrives before the frame after the press (xterm.js adds its document
/// listeners in the press's own handler), so the first move out of the
/// grid is reported too.
#[gpui_kit::test]
fn a_move_before_the_next_frame_after_a_reported_press_is_reported(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_terminal(cx, &fx);
    start_program(
        cx,
        &fx,
        "stty -icanon -echo min 1; printf '\\033[?1002h\\033[?1006hARMED\\n'; \
         x=$(dd bs=1 count=28 2>/dev/null | cat -v); \
         printf '\\033[?1002l\\033[?1006l'; stty sane; echo \"got $x\"",
        "ARMED",
    );
    let grid = bounds(cx, &fx, "terminal-grid");
    let at = cell(cx, &fx, 1, 2, false);
    let out = Point::new(cell(cx, &fx, 0, 5, false).x, grid.origin.y - px(40.));
    // The press and the move in one dispatch: no frame between them.
    cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_event(mouse_down(at, 1), cx);
        w.dispatch_event(mouse_move(out), cx);
    })
    .unwrap();
    settle(cx, &fx);
    input(cx, &fx, mouse_up(out, 1));
    wait_until(
        cx,
        &fx,
        "the move before the next frame and the release",
        |cx| {
            painted(cx, &fx)
                .iter()
                .any(|l| l == "got ^[[<0;3;2M^[[<32;6;1M^[[<0;6;1m")
        },
    );
}

/// TM review round 2, item 4: the panel's frame cost on a full screen of
/// alternating colours (every cell its own run), about 200×50. Run with
/// `cargo test --release --test ui terminal:: -- --ignored measure_terminal`;
/// prints the median frame time.
#[gpui_kit::test]
#[ignore = "measurement"]
fn measure_terminal_full_screen_frame(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    gpui_kit::VisualTestContext::from_window(fx.handle, cx)
        .simulate_resize(gpui_kit::size(px(1800.), px(1000.)));
    cx.update(|cx| AppState::update_settings(cx, |s| s.terminal_panel_height = 800.0));
    open_terminal(cx, &fx);
    settle(cx, &fx);
    let t = terminal(cx, &fx).expect("terminal");
    run_text(
        cx,
        &fx,
        "awk 'BEGIN{for(r=0;r<60;r++){l=\"\";for(c=0;c<200;c++){l=l sprintf(\"\\033[3%dmx\",c%2+1)}print l}printf \"\\033[0mDONE\\n\"}'",
        "DONE",
    );
    let size = t.read_with(cx, |t, _| t.grid_size());
    let mut times = Vec::new();
    for _ in 0..60 {
        let started = Instant::now();
        cx.update_window(fx.handle, |_, w, cx| {
            t.update(cx, |_, cx| cx.notify());
            w.render_frame(cx);
        })
        .unwrap();
        times.push(started.elapsed());
    }
    times.sort();
    eprintln!(
        "MEASURE grid {}x{}: median {:?}, p90 {:?}, min {:?}",
        size.cols,
        size.rows,
        times[times.len() / 2],
        times[times.len() * 9 / 10],
        times[0]
    );
}

/// The terminal stop holding the keyboard, found by the ring it draws: the
/// separator's (`"separator"`) or a control's (its element id).
fn terminal_stop(cx: &mut TestAppContext, fx: &Fixture) -> Option<String> {
    use gpui_kit::test::TestQueryExt as _;
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        let rings: Vec<Vec<String>> = w
            .elements()
            .into_iter()
            .filter(|e| {
                let last = format!("{:?}", e.path().last());
                last.contains("control-ring") || last.contains("resize-focus-ring")
            })
            .map(|e| e.path().iter().map(|id| format!("{id:?}")).collect())
            .collect();
        assert!(rings.len() <= 1, "one ring at a time: {rings:?}");
        let path = rings.into_iter().next()?;
        if path.last().is_some_and(|l| l.contains("resize-focus-ring")) {
            return path
                .iter()
                .any(|p| p.contains("terminal-resize"))
                .then(|| "separator".to_string());
        }
        path.get(path.len().wrapping_sub(2))
            .filter(|_| path.iter().any(|p| p.contains("terminal-panel")))
            .map(|p| p.replace("Name(\"", "").replace("\")", ""))
    })
    .unwrap()
}

/// RN-7 / DV-TAB-1 (`TerminalPanel.svelte`): xterm's textarea, inside the
/// grid after the panel's controls, is a Tab stop: Tab from Hide hands the
/// keyboard to the shell.
#[gpui_kit::test]
fn tab_from_the_terminals_controls_reaches_its_grid(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_terminal(cx, &fx);
    focus_files(cx, &fx);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    for _ in 0..80 {
        if terminal_stop(cx, &fx).as_deref() == Some("terminal-hide") {
            break;
        }
        keys(cx, &fx, "tab");
    }
    assert_eq!(terminal_stop(cx, &fx).as_deref(), Some("terminal-hide"));
    assert!(!terminal_focused(cx, &fx));
    keys(cx, &fx, "tab");
    assert!(terminal_focused(cx, &fx), "Tab reaches the grid");
    assert_eq!(terminal_stop(cx, &fx), None, "which draws no ring");
}

/// RN-7 / DV-TAB-1 (`TerminalPanel.svelte`): the panel's separator
/// (`ResizeHandle`, first in the panel) and its Hide button (`.action-btn`,
/// a `<button>`) are Tab stops in that order, each drawing its ring; Enter
/// on Hide closes the panel.
#[gpui_kit::test]
fn tab_reaches_the_terminals_separator_then_its_hide_button(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    open_terminal(cx, &fx);
    focus_files(cx, &fx);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    let mut seen = Vec::new();
    for _ in 0..80 {
        keys(cx, &fx, "tab");
        if let Some(stop) = terminal_stop(cx, &fx) {
            if seen.last() != Some(&stop) {
                seen.push(stop);
            }
            if seen.len() == 2 {
                break;
            }
        }
    }
    assert_eq!(seen, ["separator", "terminal-hide"], "in the page's order");
    keys(cx, &fx, "enter");
    assert!(!visible(cx, &fx), "Enter on Hide closes the panel");
}

/// RN-7 / DV-TAB-1: once the shell has exited its Restart button
/// (`.restart-btn`, in the overlay after `.terminal-host`) is a Tab stop
/// with a ring, the panel's last: the grid before it keeps Tab as xterm's
/// textarea does, so Shift+Tab from the stops after the panel reaches it
/// first. Enter starts a new shell.
#[gpui_kit::test]
fn tab_reaches_the_restart_button_and_enter_starts_a_new_shell(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    let panel = open_terminal(cx, &fx);
    run_command_no_prompt(cx, &fx, "exit");
    wait_until(cx, &fx, "exit and the end of output", |cx| {
        panel.read_with(cx, |p, _| p.exited() && p.output_closed())
    });
    focus_files(cx, &fx);
    cx.update_window(fx.handle, |_, w, _| w.activate_window())
        .unwrap();
    let mut first = None;
    for _ in 0..80 {
        keys(cx, &fx, "shift-tab");
        first = terminal_stop(cx, &fx).or_else(|| terminal_focused(cx, &fx).then(String::new));
        if first.is_some() {
            break;
        }
    }
    assert_eq!(first.as_deref(), Some("terminal-restart"));
    keys(cx, &fx, "enter");
    wait_until(cx, &fx, "a new shell", |cx| {
        !panel.read_with(cx, |p, _| p.exited())
    });
}

/// #2201: with the terminal open, a Tiles grid at the very height where its
/// scrollbar comes and goes settles at once. The bar must not change
/// what decides whether it shows, or the grid, the names' wrapping and the
/// terminal would shuffle from frame to frame.
#[gpui_kit::test]
fn tiles_beside_an_open_terminal_hold_still_at_the_scrollbar_threshold(cx: &mut TestAppContext) {
    let fx = fixture(cx);
    for i in 0..30 {
        fs::write(fx.root.join(format!("a long name MOFImu{i}.jpg")), "x").unwrap();
    }
    keys(cx, &fx, "f5");
    cx.dispatch_action(fx.handle, Run::keys(CommandId::ViewTiles));
    open_terminal(cx, &fx);
    let frame = |cx: &mut TestAppContext| {
        cx.update_window(fx.handle, |_, w, cx| {
            w.render_frame(cx);
            let tiles: Vec<_> = (0..30)
                .filter_map(|i| {
                    let path = fx.root.join(format!("a long name MOFImu{i}.jpg"));
                    w.try_find(SharedString::from(format!("entry-{}", s(&path))))
                        .map(|e| e.bounds())
                })
                .collect();
            let bar = w.try_find("scrollbar-strip").is_some();
            (tiles, w.find("terminal-panel").bounds(), bar)
        })
        .unwrap()
    };
    let resized = |cx: &mut TestAppContext, height: i32| {
        gpui_kit::VisualTestContext::from_window(fx.handle, cx)
            .simulate_resize(size(px(900.), px(height as f32)));
        settle(cx, &fx);
        frame(cx)
    };
    // The bar shows in a short window and not in a tall one; halve down to
    // the height where it goes.
    let (mut short, mut tall) = (700, 1500);
    assert!(resized(cx, short).2 && !resized(cx, tall).2);
    while tall - short > 1 {
        let middle = (short + tall) / 2;
        if resized(cx, middle).2 {
            short = middle;
        } else {
            tall = middle;
        }
    }
    for height in short - 8..=tall + 8 {
        let first = resized(cx, height);
        assert!(!first.0.is_empty(), "tiles at {height}px");
        assert_eq!(first.2, height <= short, "the bar at {height}px");
        for _ in 0..3 {
            assert_eq!(frame(cx), first, "a frame moved at {height}px");
        }
    }
}

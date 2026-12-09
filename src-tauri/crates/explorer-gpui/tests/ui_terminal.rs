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

mod common;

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
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, SharedString,
    TestAppContext, WindowBounds, WindowOptions,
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
    explorer_gpui::domain::wire::to_wire(p)
}

fn fixture(cx: &mut TestAppContext) -> Fixture {
    hermetic_shell();
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    fs::write(root.join("it's here.txt"), "hello-from-file\n").unwrap();
    let start = s(&root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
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

/// Alt+M T, then the first prompt.
fn open_terminal(cx: &mut TestAppContext, fx: &Fixture) -> Entity<ui::terminal::TerminalPanel> {
    keys(cx, fx, "alt-m t");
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

#[gpui_kit::test]
fn alt_m_t_opens_a_live_shell_and_toggles_it_without_ending_it(cx: &mut TestAppContext) {
    let fx = fixture(cx);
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
    let fx = fixture(cx);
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
    cx.update_window(fx.handle, |_, w, cx| w.click("terminal-restart", cx))
        .unwrap();
    wait_until(cx, &fx, "a new prompt", |cx| {
        !panel.read_with(cx, |p, _| p.exited())
            && painted(cx, &fx).iter().any(|l| l.starts_with("READY>"))
    });
    assert_ne!(panel.read_with(cx, |p, _| p.terminal_id()), first);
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
        saved, 338.0,
        "the top edge moves to the pointer: 240 + 100 - 2"
    );
    let top = cx
        .update_window(fx.handle, |_, w, _| {
            w.find("terminal-panel").bounds().origin.y
        })
        .unwrap();
    assert_eq!(
        top,
        y - px(100.),
        "the panel's top sits under the released pointer"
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
    // Alt+M T now opens nothing.
    cx.dispatch_action(fx.handle, Run(CommandId::ToggleTerminal));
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
    keys(cx, &fx, "ctrl-v");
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
    let fx = fixture(cx);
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
    let fx = fixture(cx);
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

/// LB:window-keyboard (`window-keyboard.spec.ts` "cold terminal import /
/// deferred terminal layout preserves a newer dialog or filter
/// interaction"): Quick Open or the filter, opened while the new shell is
/// still starting, keeps the keyboard when the shell comes up.
#[gpui_kit::test]
fn a_dialog_or_filter_opened_while_the_shell_starts_keeps_the_keyboard(cx: &mut TestAppContext) {
    for destination in ["dialog", "filter"] {
        let fx = fixture(cx);
        cx.simulate_keystrokes(fx.handle, "alt-m t");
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
    rebind(cx, &fx, &[("view.focusFilesSidebar", "Alt+M T")]);
    open_terminal(cx, &fx);
    assert!(visible(cx, &fx));
}

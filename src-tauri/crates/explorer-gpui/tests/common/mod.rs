//! Helpers shared by the headless UI suites.
//!
//! Including this module runs [`sandbox`]'s constructor before `main`: the
//! binary gets private XDG homes in the temp directory, on its fixtures'
//! filesystem, so nothing a test trashes can reach the user's trash. Any
//! suite that can trash, delete or write user data must `mod common;`.

pub mod ai;
pub mod github;
pub mod graph;
pub mod layout;
pub mod paint;
pub mod sandbox;
pub mod textarea;

use std::time::Duration;

/// Sets a folder's modification time. A folder opens as a file only on
/// Unix; Windows needs backup semantics and write-attributes access.
#[allow(dead_code)] // Only the thumbnail suites freeze a folder's tick.
pub fn set_dir_mtime(dir: &std::path::Path, at: std::time::SystemTime) {
    #[cfg(windows)]
    let handle = {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        std::fs::OpenOptions::new()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(dir)
    };
    #[cfg(not(windows))]
    let handle = std::fs::File::open(dir);
    handle.unwrap().set_modified(at).unwrap();
}

/// `path` as the app spells it: one separator style throughout. `Path::join`
/// keeps a `/` in `join("a/b")`, which on Windows leaves a mixed path the
/// listing's own `\`-joined paths would never equal.
#[allow(dead_code)] // Not every suite names paths.
pub fn wire(path: &std::path::Path) -> String {
    explorer_gpui::domain::paths::normalize_input(&explorer_gpui::domain::wire::to_wire(path), None)
}

/// `path` spelled with `/` on every OS, as git reports a repository root and
/// the manual-hidden file keys a folder.
#[allow(dead_code)] // Only suites comparing git roots or hidden keys.
pub fn slashed(path: &std::path::Path) -> String {
    wire(path).replace('\\', "/")
}

/// `path` (a wire path under `root`) as the `/`-separated name relative to
/// it, whichever separator the host's listing joins with.
#[allow(dead_code)] // Not every suite lists rows.
pub fn rel_to(root: &str, path: &str) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .trim_start_matches(['/', '\\'])
        .replace('\\', "/")
}

/// `chord` (written Ctrl+key) as a text field takes it: macOS binds the
/// clipboard, select-all and undo keys on Cmd there (Ctrl+A is "start of
/// line"); elsewhere they are Ctrl. A list's select-all answers to both.
#[allow(dead_code)] // Not every suite types into a field.
pub fn field_chord(chord: &str) -> String {
    swap_ctrl(chord, "cmd-")
}

/// `chord` (written Ctrl+key) as a text field's word motion takes it:
/// Option on macOS (`alt-left`, `alt-backspace`), Ctrl elsewhere.
#[allow(dead_code)] // Not every suite types into a field.
pub fn word_chord(chord: &str) -> String {
    swap_ctrl(chord, "alt-")
}

fn swap_ctrl(chord: &str, mac: &str) -> String {
    match chord.strip_prefix("ctrl-") {
        Some(rest) if cfg!(target_os = "macos") => format!("{mac}{rest}"),
        _ => chord.to_string(),
    }
}

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext};

/// Runs the test scheduler and draws `rounds` frames, then, while a file
/// mutation or a blocking job (a listing, a watch registration) started by
/// the app is still running on the platform runtime (off GPUI's test
/// scheduler, `ui::mutations::settled`), keeps doing so for up to 20 s of
/// real time. A conflict prompt or a registration stalled or hung by the
/// test counts as settled.
#[allow(dead_code)] // Not every suite that shares `common` settles through it.
pub fn settle(cx: &mut TestAppContext, handle: AnyWindowHandle, rounds: usize) {
    // Platform workers wake GPUI's scheduler from their own threads.
    cx.executor().allow_parking();
    let pass = |cx: &mut TestAppContext| {
        for _ in 0..rounds {
            cx.run_until_parked();
            // A frame runs the callbacks queued for it, then draws, as
            // the platform's frame source does.
            cx.update_window(handle, |_, w, cx| {
                w.simulate_next_frame(cx);
                w.render_frame(cx)
            })
            .unwrap();
        }
    };
    pass(cx);
    for _ in 0..4000 {
        if cx.update(|cx| explorer_gpui::ui::mutations::settled(cx)) {
            pass(cx);
            if cx.update(|cx| explorer_gpui::ui::mutations::settled(cx)) {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
        pass(cx);
    }
    panic!("platform work never settled");
}

/// Runs `n` frames as the platform's frame source does: each runs the
/// callbacks queued for it, then draws only if the window asked for a
/// redraw. [`settle`] draws every round, so it cannot see a redraw that was
/// asked for mid-frame (`Window::refresh` ignores it) and so never came.
#[allow(dead_code)] // Not every suite that shares `common` needs it.
pub fn platform_frames(cx: &mut TestAppContext, handle: AnyWindowHandle, n: usize) {
    let id = handle.window_id().as_u64();
    for _ in 0..n {
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| w.simulate_next_frame(cx))
            .unwrap();
        let dirty = cx.update(|cx| {
            cx.debug_state()["windows"]
                .as_array()
                .and_then(|ws| ws.iter().find(|w| w["id"] == id))
                .is_some_and(|w| w["frame"]["dirty"] == true)
        });
        if dirty {
            cx.update_window(handle, |_, w, cx| w.draw(cx).clear(cx))
                .unwrap();
        }
    }
}

/// Drags with the left button from `from` to `to` (window px) in six
/// moves, as the platform delivers a pointer drag.
#[allow(dead_code)] // Not every suite that shares `common` drags.
pub fn drag(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    from: gpui_kit::Point<gpui_kit::Pixels>,
    to: gpui_kit::Point<gpui_kit::Pixels>,
) {
    use gpui_kit::{
        InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    };
    let send = |cx: &mut TestAppContext, e: gpui_kit::PlatformInput| {
        cx.update_window(handle, |_, w, cx| {
            w.dispatch_event(e, cx);
        })
        .unwrap();
    };
    let moved = |position, held: bool| {
        MouseMoveEvent {
            position,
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
    for step in 1..=6 {
        let f = step as f32 / 6.;
        let at = gpui_kit::point(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f);
        send(cx, moved(at, true));
    }
    send(
        cx,
        MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            modifiers: Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input(),
    );
}

/// TEXT-O1 (polish spec 103): the width the window's last frame painted the
/// first text whose label `is` takes at, and the width WebKit gives it inside a form
/// control (`button`, `select`: `letter-spacing: normal` from the UA
/// stylesheet), both shaped in the UI face at the size it was painted at.
/// The body's -0.01em reaching a control's text makes the first narrower.
#[allow(dead_code)] // Only the suites with such controls measure them.
pub fn form_control_text_widths(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    is: impl Fn(&str) -> bool,
) -> (f32, f32) {
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        let text = gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|t| is(t.text()))
            .expect("the control's text is painted");
        let label = text.text();
        let run = gpui_kit::TextRun {
            len: label.len(),
            font: gpui_kit::font(explorer_gpui::ui::theme::UI_FONT),
            color: gpui_kit::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let width = |spacing| {
            let line = w.text_system().layout_line_with_spacing(
                label,
                text.font_size(),
                std::slice::from_ref(&run),
                None,
                spacing,
            );
            f32::from(line.width)
        };
        (width(text.letter_spacing()), width(gpui_kit::px(0.)))
    })
    .unwrap()
}

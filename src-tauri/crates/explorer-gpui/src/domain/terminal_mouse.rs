//! Mouse reporting and alternate scroll: what a click, drag or wheel over
//! the terminal sends to an application that asked for the mouse
//! (xterm.js `CoreMouseService` and its `DEFAULT`/`SGR` encodings, and
//! the wheel-to-arrows of a buffer without scrollback), as xterm.js 6.0.0
//! (the version the WebView pins) does them. Pure: the panel
//! reads the modes from the emulator and writes the bytes.

/// Which mouse events the application asked for (DECSET 1000/1002/1003;
/// the emulator keeps at most one).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tracking {
    /// No tracking: the pointer selects and the wheel scrolls.
    #[default]
    Off,
    /// 1000 (VT200): presses, releases and the wheel.
    Click,
    /// 1002: those and moves with a button held.
    Drag,
    /// 1003: those and every move.
    Motion,
}

/// The terminal modes that change what the mouse does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MouseModes {
    pub tracking: Tracking,
    /// 1006: `ESC [ < b ; x ; y M/m` instead of `ESC [ M bxy`.
    pub sgr: bool,
    /// The alternate screen (1049) is shown: it has no scrollback, so the
    /// wheel sends arrow keys (xterm.js never reads DECSET 1007).
    pub alt_screen: bool,
    /// DECCKM: those arrows are `ESC O A/B`.
    pub app_cursor: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

/// A pointer event over the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseEvent {
    Press(Button),
    Release(Button),
    /// The pointer entered another cell, with this button held, if any.
    Move(Option<Button>),
    /// One wheel event; `up` scrolls toward the history.
    Wheel {
        up: bool,
    },
}

/// The modifiers held, as reported to the application.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}

/// Whether the application takes a press: tracking is on and the
/// modifiers do not force a selection (xterm.js `shouldForceSelection`:
/// Shift off macOS; on macOS only Option with
/// `macOptionClickForcesSelection`, which the WebView leaves off).
pub fn app_takes_pointer(modes: &MouseModes, mods: Mods, mac: bool) -> bool {
    let forces_selection = !mac && mods.shift;
    modes.tracking != Tracking::Off && !forces_selection
}

/// The bytes `event` at screen cell `(col, row)` (0-based) sends, `None`
/// when the tracking mode does not report it or the default encoding
/// cannot carry the cell.
pub fn report(
    modes: &MouseModes,
    event: MouseEvent,
    mods: Mods,
    col: usize,
    row: usize,
) -> Option<Vec<u8>> {
    let wanted = match (modes.tracking, event) {
        (Tracking::Off, _) => false,
        (_, MouseEvent::Press(_) | MouseEvent::Release(_) | MouseEvent::Wheel { .. }) => true,
        (Tracking::Click, MouseEvent::Move(_)) => false,
        (Tracking::Drag, MouseEvent::Move(held)) => held.is_some(),
        (Tracking::Motion, MouseEvent::Move(_)) => true,
    };
    if !wanted {
        return None;
    }
    let mut code: u32 = if mods.ctrl { 16 } else { 0 }
        | if mods.shift { 4 } else { 0 }
        | if mods.alt { 8 } else { 0 };
    let button = |b: Button| match b {
        Button::Left => 0,
        Button::Middle => 1,
        Button::Right => 2,
    };
    match event {
        MouseEvent::Press(b) => code |= button(b),
        // The default encoding cannot say which button was released.
        MouseEvent::Release(b) => code |= if modes.sgr { button(b) } else { 3 },
        MouseEvent::Move(held) => code |= 32 | held.map_or(3, button),
        MouseEvent::Wheel { up } => code |= 64 | u32::from(!up),
    }
    let (x, y) = (col + 1, row + 1);
    if modes.sgr {
        let last = if matches!(event, MouseEvent::Release(_)) {
            'm'
        } else {
            'M'
        };
        return Some(format!("\x1b[<{code};{x};{y}{last}").into_bytes());
    }
    // `ESC [ M` then each value + 32 as one byte. The shell's input is
    // text, so a value past ASCII cannot be sent (xterm.js sends none past
    // 255).
    let byte = |v: u32| u8::try_from(v + 32).ok().filter(u8::is_ascii);
    let (b, x, y) = (byte(code)?, byte(x as u32)?, byte(y as u32)?);
    Some(vec![0x1b, b'[', b'M', b, x, y])
}

/// What one wheel event of `lines` lines (positive: up, into the history)
/// does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wheel {
    /// Bytes for the application: a mouse report or arrow keys.
    Send(Vec<u8>),
    /// Scroll the scrollback.
    Scroll(i32),
    Nothing,
}

/// xterm.js's `fastScrollSensitivity` default: Alt scrolls five times as far.
pub const FAST_SCROLL: i32 = 5;

/// The wheel (xterm.js's `wheel` listeners): reported while the
/// application tracks the mouse, one arrow key per wheel event while the
/// buffer has no scrollback (the alternate screen), else the scrollback.
/// With Shift held `consumeWheelEvent` takes no lines, so neither a report
/// nor an arrow is sent. The scrollback scrolls through VS Code's
/// `ScrollableElement`: off macOS Shift turns the wheel sideways (the
/// terminal has nothing to scroll there), and Alt scrolls
/// [`FAST_SCROLL`] times as far.
pub fn wheel(
    modes: &MouseModes,
    lines: i32,
    mods: Mods,
    col: usize,
    row: usize,
    mac: bool,
) -> Wheel {
    if lines == 0 {
        return Wheel::Nothing;
    }
    let up = lines > 0;
    if modes.tracking != Tracking::Off {
        if mods.shift {
            return Wheel::Nothing;
        }
        return report(modes, MouseEvent::Wheel { up }, mods, col, row)
            .map_or(Wheel::Nothing, Wheel::Send);
    }
    if modes.alt_screen {
        if mods.shift {
            return Wheel::Nothing;
        }
        let arrow: &[u8] = match (modes.app_cursor, up) {
            (true, true) => b"\x1bOA",
            (true, false) => b"\x1bOB",
            (false, true) => b"\x1b[A",
            (false, false) => b"\x1b[B",
        };
        return Wheel::Send(arrow.to_vec());
    }
    if mods.shift && !mac {
        return Wheel::Nothing;
    }
    Wheel::Scroll(if mods.alt { lines * FAST_SCROLL } else { lines })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modes(tracking: Tracking, sgr: bool) -> MouseModes {
        MouseModes {
            tracking,
            sgr,
            ..MouseModes::default()
        }
    }

    const NONE: Mods = Mods {
        shift: false,
        alt: false,
        ctrl: false,
    };

    fn sent(bytes: Option<Vec<u8>>) -> Option<String> {
        bytes.map(|b| String::from_utf8(b).unwrap())
    }

    /// SGR (1006): 1-based cells, `M` for presses and moves, `m` for the
    /// release naming its button, modifiers and motion in the code.
    #[test]
    fn sgr_reports_presses_releases_moves_and_the_wheel() {
        let m = modes(Tracking::Click, true);
        let r = |e, mods| sent(report(&m, e, mods, 2, 1));
        assert_eq!(
            r(MouseEvent::Press(Button::Left), NONE).as_deref(),
            Some("\x1b[<0;3;2M")
        );
        assert_eq!(
            r(MouseEvent::Release(Button::Left), NONE).as_deref(),
            Some("\x1b[<0;3;2m")
        );
        assert_eq!(
            r(MouseEvent::Press(Button::Right), NONE).as_deref(),
            Some("\x1b[<2;3;2M")
        );
        assert_eq!(
            r(MouseEvent::Release(Button::Middle), NONE).as_deref(),
            Some("\x1b[<1;3;2m")
        );
        let ctrl_alt = Mods {
            ctrl: true,
            alt: true,
            shift: false,
        };
        assert_eq!(
            r(MouseEvent::Press(Button::Left), ctrl_alt).as_deref(),
            Some("\x1b[<24;3;2M")
        );
        assert_eq!(
            r(MouseEvent::Wheel { up: true }, NONE).as_deref(),
            Some("\x1b[<64;3;2M")
        );
        assert_eq!(
            r(MouseEvent::Wheel { up: false }, NONE).as_deref(),
            Some("\x1b[<65;3;2M")
        );
        // 1000 reports no moves.
        assert_eq!(r(MouseEvent::Move(Some(Button::Left)), NONE), None);
        // 1002 reports a drag, not a bare move; 1003 both.
        let drag = modes(Tracking::Drag, true);
        assert_eq!(
            sent(report(
                &drag,
                MouseEvent::Move(Some(Button::Left)),
                NONE,
                4,
                0
            ))
            .as_deref(),
            Some("\x1b[<32;5;1M")
        );
        assert_eq!(report(&drag, MouseEvent::Move(None), NONE, 4, 0), None);
        let any = modes(Tracking::Motion, true);
        assert_eq!(
            sent(report(&any, MouseEvent::Move(None), NONE, 4, 0)).as_deref(),
            Some("\x1b[<35;5;1M")
        );
        // Nothing without tracking.
        assert_eq!(
            report(
                &modes(Tracking::Off, true),
                MouseEvent::Press(Button::Left),
                NONE,
                0,
                0
            ),
            None
        );
    }

    /// The default encoding: `ESC [ M` and three bytes offset by 32; a
    /// release is button 3; a cell past ASCII cannot be sent.
    #[test]
    fn the_default_encoding_offsets_by_32_and_stops_past_ascii() {
        let m = modes(Tracking::Click, false);
        assert_eq!(
            report(&m, MouseEvent::Press(Button::Left), NONE, 2, 1),
            Some(b"\x1b[M #\"".to_vec())
        );
        assert_eq!(
            report(&m, MouseEvent::Release(Button::Left), NONE, 2, 1),
            Some(b"\x1b[M##\"".to_vec())
        );
        assert_eq!(
            report(&m, MouseEvent::Wheel { up: false }, NONE, 0, 0),
            Some(b"\x1b[Ma!!".to_vec())
        );
        assert_eq!(
            report(&m, MouseEvent::Press(Button::Left), NONE, 94, 0),
            Some(b"\x1b[M \x7f!".to_vec())
        );
        assert_eq!(
            report(&m, MouseEvent::Press(Button::Left), NONE, 95, 0),
            None
        );
        assert_eq!(
            report(&m, MouseEvent::Press(Button::Left), NONE, 10_000, 0),
            None
        );
    }

    /// xterm.js 6 `shouldForceSelection`: off macOS Shift keeps the
    /// pointer for selection; on macOS only Option does, and only with
    /// `macOptionClickForcesSelection`, which the WebView leaves off, so a
    /// Shift+click is reported there.
    #[test]
    fn shift_forces_selection_except_on_macos() {
        let m = modes(Tracking::Drag, true);
        let shift = Mods {
            shift: true,
            ..NONE
        };
        let option = Mods { alt: true, ..NONE };
        assert!(app_takes_pointer(&m, NONE, false));
        assert!(!app_takes_pointer(&m, shift, false));
        assert!(app_takes_pointer(&m, option, false));
        assert!(app_takes_pointer(&m, shift, true));
        assert!(app_takes_pointer(&m, option, true));
        assert!(!app_takes_pointer(&MouseModes::default(), NONE, false));
    }

    /// xterm.js 6's wheel: reported while tracked, but `consumeWheelEvent`
    /// takes nothing with Shift held (no report, no arrows); one arrow per
    /// wheel event while the buffer has no scrollback (the alternate
    /// screen), whatever DECSET 1007 says; the scrollback otherwise.
    #[test]
    fn the_wheel_reports_sends_arrows_or_scrolls() {
        let shift = Mods {
            shift: true,
            ..NONE
        };
        assert_eq!(
            wheel(&MouseModes::default(), 3, NONE, 0, 0, false),
            Wheel::Scroll(3)
        );
        assert_eq!(
            wheel(&MouseModes::default(), 3, shift, 0, 0, true),
            Wheel::Scroll(3)
        );
        assert_eq!(
            wheel(&MouseModes::default(), 0, NONE, 0, 0, false),
            Wheel::Nothing
        );
        let alt = MouseModes {
            alt_screen: true,
            ..MouseModes::default()
        };
        assert_eq!(
            wheel(&alt, 2, NONE, 0, 0, false),
            Wheel::Send(b"\x1b[A".to_vec())
        );
        assert_eq!(
            wheel(&alt, -1, NONE, 0, 0, false),
            Wheel::Send(b"\x1b[B".to_vec())
        );
        assert_eq!(wheel(&alt, 1, shift, 0, 0, false), Wheel::Nothing);
        let app = MouseModes {
            app_cursor: true,
            ..alt
        };
        assert_eq!(
            wheel(&app, -2, NONE, 0, 0, false),
            Wheel::Send(b"\x1bOB".to_vec())
        );
        let tracked = MouseModes {
            tracking: Tracking::Click,
            sgr: true,
            ..alt
        };
        assert_eq!(
            wheel(&tracked, 1, NONE, 1, 1, false),
            Wheel::Send(b"\x1b[<64;2;2M".to_vec())
        );
        assert_eq!(wheel(&tracked, 1, shift, 1, 1, false), Wheel::Nothing);
        let tracked_main = MouseModes {
            alt_screen: false,
            ..tracked
        };
        assert_eq!(wheel(&tracked_main, 1, shift, 1, 1, false), Wheel::Nothing);
    }

    /// TM review round 2, items 4 and 5: the scrollback's wheel is VS Code's
    /// `ScrollableElement` in xterm.js 6. Off macOS Shift turns it sideways,
    /// where the terminal has nothing to scroll; on macOS it scrolls as
    /// before. Alt scrolls `fastScrollSensitivity` (5) times as far, up and
    /// down, and Ctrl as usual.
    #[test]
    fn shift_wheel_is_sideways_off_macos_and_alt_wheel_scrolls_five_times_as_far() {
        let main = MouseModes::default();
        let (shift, alt, ctrl) = (
            Mods {
                shift: true,
                ..NONE
            },
            Mods { alt: true, ..NONE },
            Mods { ctrl: true, ..NONE },
        );
        assert_eq!(wheel(&main, 3, shift, 0, 0, false), Wheel::Nothing);
        assert_eq!(wheel(&main, -3, shift, 0, 0, false), Wheel::Nothing);
        assert_eq!(wheel(&main, 3, shift, 0, 0, true), Wheel::Scroll(3));
        for mac in [false, true] {
            assert_eq!(wheel(&main, 2, alt, 0, 0, mac), Wheel::Scroll(10));
            assert_eq!(wheel(&main, -1, alt, 0, 0, mac), Wheel::Scroll(-5));
            assert_eq!(wheel(&main, 2, ctrl, 0, 0, mac), Wheel::Scroll(2));
        }
    }
}

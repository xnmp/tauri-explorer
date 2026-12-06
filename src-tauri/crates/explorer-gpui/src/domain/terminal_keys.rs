//! The integrated terminal's keyboard (#139): which keys a focused terminal
//! owns (`domain/terminal-keys.ts`, #249, #496, #608), and the bytes a key
//! press sends to the shell (what xterm.js writes for it).
//!
//! A focused terminal owns every key except a small allowlist: Quick Open,
//! the Command Palette, previous/next tab (Ctrl+PageUp/PageDown) and the
//! terminal-toggle chord itself. Everything else, Ctrl+C, Ctrl+F and other
//! Explorer chords included, reaches the terminal application.

use crate::domain::commands::CommandId;
use crate::domain::keybindings::Stroke;

/// A key press as GPUI reports it, without GPUI.
#[derive(Debug, Clone, Copy)]
pub struct KeyPress<'a> {
    /// GPUI's key name ("a", "enter", "up", "f5", "space").
    pub key: &'a str,
    /// The text the press types, when it types any.
    pub key_char: Option<&'a str>,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// Cmd on macOS, the Windows/Super key elsewhere.
    pub cmd: bool,
}

impl KeyPress<'_> {
    pub fn stroke(&self) -> Stroke {
        Stroke {
            ctrl: self.ctrl,
            alt: self.alt,
            shift: self.shift,
            cmd: self.cmd,
            key: self.key.to_string(),
        }
    }

    fn is_modifier(&self) -> bool {
        matches!(
            self.key,
            "shift" | "control" | "alt" | "platform" | "function" | "capslock"
        )
    }
}

/// The terminal modes that change what a key sends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modes {
    /// DECCKM: arrows and Home/End send `ESC O x` instead of `ESC [ x`.
    pub app_cursor: bool,
    /// DECSET 2004: pastes are wrapped in `ESC[200~ … ESC[201~`.
    pub bracketed_paste: bool,
}

/// `getAlwaysActiveTerminalCommandId`: the core command a press may claim
/// from a focused terminal, if any (exactly one of Ctrl/Cmd, no Alt).
pub fn core_command(stroke: &Stroke) -> Option<CommandId> {
    if stroke.ctrl == stroke.cmd || stroke.alt {
        return None;
    }
    if stroke.key == "p" {
        return Some(if stroke.shift {
            CommandId::CommandPalette
        } else {
            CommandId::QuickOpen
        });
    }
    if stroke.shift {
        return None;
    }
    match stroke.key.as_str() {
        "pageup" => Some(CommandId::PrevTab),
        "pagedown" => Some(CommandId::NextTab),
        _ => None,
    }
}

/// Where a key pressed in a focused terminal goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// Run this Explorer command (an allowlisted one, or the toggle).
    Command(CommandId),
    /// Neither: the first step of the toggle chord, or a bare modifier.
    Swallow,
    /// The terminal application's.
    Terminal,
}

/// Routes key presses in a focused terminal. It tracks the toggle chord's
/// first step itself: Explorer's own chord matching never sees a
/// terminal-owned key, so an unrelated chord sharing that prefix ("Alt+M B")
/// cannot complete, and a mismatching suffix ends the chord and goes to the
/// terminal (#608).
#[derive(Debug, Default)]
pub struct KeyRouter {
    pending: Option<Stroke>,
}

impl KeyRouter {
    /// `core_bound(id, stroke)`: whether `stroke` is a binding of the
    /// available core command `id`. `toggles`: the terminal-toggle bindings
    /// (one or two steps each), with the command each runs.
    pub fn route(
        &mut self,
        press: &KeyPress<'_>,
        core_bound: impl Fn(CommandId, &Stroke) -> bool,
        toggles: &[(CommandId, Vec<Stroke>)],
    ) -> Route {
        if press.is_modifier() {
            return Route::Swallow;
        }
        let stroke = press.stroke();
        if let Some(prefix) = self.pending.take() {
            let done = toggles
                .iter()
                .find(|(_, steps)| steps.len() == 2 && steps[0] == prefix && steps[1] == stroke);
            return match done {
                Some((id, _)) => Route::Command(*id),
                None => Route::Terminal,
            };
        }
        if let Some(id) = core_command(&stroke).filter(|id| core_bound(*id, &stroke)) {
            return Route::Command(id);
        }
        if let Some((id, _)) = toggles
            .iter()
            .find(|(_, steps)| steps.len() == 1 && steps[0] == stroke)
        {
            return Route::Command(*id);
        }
        if toggles
            .iter()
            .any(|(_, steps)| steps.len() == 2 && steps[0] == stroke)
        {
            self.pending = Some(stroke);
            return Route::Swallow;
        }
        Route::Terminal
    }

    /// Focus left the terminal: a started toggle chord ends.
    pub fn reset(&mut self) {
        self.pending = None;
    }
}

/// A terminal-owned press that is not sent as keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Special {
    /// The primary clipboard modifier + V pastes the clipboard's text
    /// (#374; Cmd on macOS, #403).
    Paste,
}

/// Paste and the macOS line-editing defaults (`defaultTerminalShortcuts`,
/// #404) come before plain key encoding.
pub fn special(press: &KeyPress<'_>, mac: bool) -> Option<Special> {
    let primary_only = if mac {
        press.cmd && !press.ctrl && !press.alt && !press.shift
    } else {
        press.ctrl && !press.alt && !press.cmd && !press.shift
    };
    (primary_only && press.key == "v").then_some(Special::Paste)
}

/// macOS readline motions for keys zsh leaves unbound (#404).
fn mac_line_editing(press: &KeyPress<'_>) -> Option<&'static [u8]> {
    let plain = !press.ctrl && !press.alt && !press.cmd && !press.shift;
    let alt_only = press.alt && !press.ctrl && !press.cmd && !press.shift;
    match press.key {
        "home" if plain => Some(b"\x01"),
        "end" if plain => Some(b"\x05"),
        "left" if alt_only => Some(b"\x1bb"),
        "right" if alt_only => Some(b"\x1bf"),
        _ => None,
    }
}

/// xterm's modifier parameter: 1 + Shift + 2·Alt + 4·Ctrl.
fn modifier_param(press: &KeyPress<'_>) -> u8 {
    1 + u8::from(press.shift) + 2 * u8::from(press.alt) + 4 * u8::from(press.ctrl)
}

/// `ESC [ 1 ; m X` with modifiers, else `ESC O X` (application mode) or
/// `ESC [ X`.
fn cursor_key(press: &KeyPress<'_>, letter: u8, app: bool) -> Vec<u8> {
    let m = modifier_param(press);
    if m > 1 {
        format!("\x1b[1;{m}{}", letter as char).into_bytes()
    } else if app {
        vec![0x1b, b'O', letter]
    } else {
        vec![0x1b, b'[', letter]
    }
}

/// `ESC [ n ~`, or `ESC [ n ; m ~` with modifiers.
fn tilde_key(press: &KeyPress<'_>, n: u8) -> Vec<u8> {
    let m = modifier_param(press);
    if m > 1 {
        format!("\x1b[{n};{m}~").into_bytes()
    } else {
        format!("\x1b[{n}~").into_bytes()
    }
}

/// The control byte for Ctrl + `key`, if it has one.
fn control_byte(key: &str) -> Option<u8> {
    let mut chars = key.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return (key == "space").then_some(0);
    }
    match c {
        'a'..='z' => Some(c as u8 - b'a' + 1),
        '@' | '2' | ' ' => Some(0),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '-' | '7' | '/' => Some(0x1f),
        '?' | '8' => Some(0x7f),
        _ => None,
    }
}

fn with_alt(alt: bool, mut bytes: Vec<u8>) -> Vec<u8> {
    if alt {
        bytes.insert(0, 0x1b);
    }
    bytes
}

/// The bytes a terminal-owned press sends to the shell, as xterm.js sends
/// them; `None` when it sends nothing (Cmd shortcuts, bare modifiers).
pub fn encode(press: &KeyPress<'_>, modes: Modes, mac: bool) -> Option<Vec<u8>> {
    if press.is_modifier() || press.cmd {
        return None;
    }
    if mac {
        if let Some(seq) = mac_line_editing(press) {
            return Some(seq.to_vec());
        }
    }
    let app = modes.app_cursor;
    let bytes = match press.key {
        "up" => cursor_key(press, b'A', app),
        "down" => cursor_key(press, b'B', app),
        "right" => cursor_key(press, b'C', app),
        "left" => cursor_key(press, b'D', app),
        "home" => cursor_key(press, b'H', app),
        "end" => cursor_key(press, b'F', app),
        "insert" => tilde_key(press, 2),
        "delete" => tilde_key(press, 3),
        "pageup" => tilde_key(press, 5),
        "pagedown" => tilde_key(press, 6),
        "enter" => with_alt(press.alt, vec![b'\r']),
        "escape" => with_alt(press.alt, vec![0x1b]),
        "tab" if press.shift => b"\x1b[Z".to_vec(),
        "tab" => with_alt(press.alt, vec![b'\t']),
        "backspace" if press.ctrl => with_alt(press.alt, vec![0x08]),
        "backspace" => with_alt(press.alt, vec![0x7f]),
        key if key.len() > 1 && key.starts_with('f') && key[1..].parse::<u8>().is_ok() => {
            let n: u8 = key[1..].parse().ok()?;
            let m = modifier_param(press);
            match n {
                1..=4 => {
                    let letter = b"PQRS"[usize::from(n - 1)];
                    if m > 1 {
                        format!("\x1b[1;{m}{}", letter as char).into_bytes()
                    } else {
                        vec![0x1b, b'O', letter]
                    }
                }
                5..=12 => {
                    const CODES: [u8; 8] = [15, 17, 18, 19, 20, 21, 23, 24];
                    tilde_key(press, CODES[usize::from(n - 5)])
                }
                _ => return None,
            }
        }
        key if press.ctrl => with_alt(press.alt, vec![control_byte(key)?]),
        "space" => with_alt(press.alt, vec![b' ']),
        key => {
            let text = press.key_char.unwrap_or(key);
            if text.is_empty() || (press.key_char.is_none() && key.chars().count() != 1) {
                return None;
            }
            with_alt(press.alt, text.as_bytes().to_vec())
        }
    };
    Some(bytes)
}

/// The bytes a paste sends (`encodeTerminalPaste`): line endings become CR,
/// bracketed when the application asked for it, so a shell does not run
/// pasted lines.
pub fn encode_paste(text: &str, modes: Modes) -> Vec<u8> {
    let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
    if modes.bracketed_paste {
        format!("\x1b[200~{normalized}\x1b[201~").into_bytes()
    } else {
        normalized.into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::keybindings::parse;

    fn press(key: &str) -> KeyPress<'_> {
        KeyPress {
            key,
            key_char: None,
            ctrl: false,
            alt: false,
            shift: false,
            cmd: false,
        }
    }

    fn typed<'a>(key: &'a str, text: &'a str) -> KeyPress<'a> {
        KeyPress {
            key_char: Some(text),
            ..press(key)
        }
    }

    fn ctrl(key: &str) -> KeyPress<'_> {
        KeyPress {
            ctrl: true,
            ..press(key)
        }
    }

    fn enc(p: KeyPress<'_>) -> Option<Vec<u8>> {
        encode(&p, Modes::default(), false)
    }

    #[test]
    fn printable_keys_send_their_text_and_alt_prefixes_escape() {
        assert_eq!(enc(typed("a", "a")), Some(b"a".to_vec()));
        assert_eq!(
            enc(KeyPress {
                shift: true,
                ..typed("a", "A")
            }),
            Some(b"A".to_vec())
        );
        assert_eq!(enc(typed("e", "é")), Some("é".as_bytes().to_vec()));
        assert_eq!(
            enc(KeyPress {
                alt: true,
                ..typed("b", "b")
            }),
            Some(b"\x1bb".to_vec())
        );
        assert_eq!(enc(press("space")), Some(b" ".to_vec()));
    }

    #[test]
    fn control_combos_send_control_bytes() {
        assert_eq!(enc(ctrl("c")), Some(vec![3]), "SIGINT");
        assert_eq!(enc(ctrl("d")), Some(vec![4]), "EOF");
        assert_eq!(enc(ctrl("z")), Some(vec![26]));
        assert_eq!(enc(ctrl("[")), Some(vec![27]));
        assert_eq!(enc(ctrl("space")), Some(vec![0]));
        assert_eq!(enc(ctrl("backspace")), Some(vec![8]));
        assert_eq!(enc(ctrl(";")), None, "no control byte");
    }

    #[test]
    fn named_keys_follow_xterm_and_the_cursor_mode() {
        assert_eq!(enc(press("enter")), Some(b"\r".to_vec()));
        assert_eq!(enc(press("backspace")), Some(vec![0x7f]));
        assert_eq!(enc(press("tab")), Some(b"\t".to_vec()));
        assert_eq!(
            enc(KeyPress {
                shift: true,
                ..press("tab")
            }),
            Some(b"\x1b[Z".to_vec())
        );
        assert_eq!(enc(press("up")), Some(b"\x1b[A".to_vec()));
        let app = Modes {
            app_cursor: true,
            ..Modes::default()
        };
        assert_eq!(
            encode(&press("up"), app, false),
            Some(b"\x1bOA".to_vec()),
            "vim/less switch to application cursor keys"
        );
        assert_eq!(enc(ctrl("right")), Some(b"\x1b[1;5C".to_vec()));
        assert_eq!(enc(press("delete")), Some(b"\x1b[3~".to_vec()));
        assert_eq!(enc(press("pageup")), Some(b"\x1b[5~".to_vec()));
        assert_eq!(enc(press("f1")), Some(b"\x1bOP".to_vec()));
        assert_eq!(enc(press("f5")), Some(b"\x1b[15~".to_vec()));
        assert_eq!(enc(press("f12")), Some(b"\x1b[24~".to_vec()));
        assert_eq!(enc(press("f13")), None);
    }

    #[test]
    fn modifiers_and_cmd_shortcuts_send_nothing() {
        assert_eq!(enc(press("shift")), None);
        assert_eq!(
            enc(KeyPress {
                cmd: true,
                ..typed("c", "c")
            }),
            None
        );
        assert_eq!(enc(press("weird-key")), None, "unknown names type nothing");
    }

    #[test]
    fn mac_home_end_and_option_arrows_are_readline_motions() {
        assert_eq!(
            encode(&press("home"), Modes::default(), true),
            Some(vec![1])
        );
        let alt_left = KeyPress {
            alt: true,
            ..press("left")
        };
        assert_eq!(
            encode(&alt_left, Modes::default(), true),
            Some(b"\x1bb".to_vec())
        );
        assert_eq!(
            encode(&press("home"), Modes::default(), false),
            Some(b"\x1b[H".to_vec()),
            "elsewhere the native key"
        );
    }

    #[test]
    fn pastes_normalise_line_endings_and_bracket_on_request() {
        assert_eq!(encode_paste("a\nb\r\nc", Modes::default()), b"a\rb\rc");
        let bracketed = Modes {
            bracketed_paste: true,
            ..Modes::default()
        };
        assert_eq!(encode_paste("ls\n", bracketed), b"\x1b[200~ls\r\x1b[201~");
        assert_eq!(special(&ctrl("v"), false), Some(Special::Paste));
        assert_eq!(special(&ctrl("v"), true), None, "Cmd+V on macOS");
        let cmd_v = KeyPress {
            cmd: true,
            ..press("v")
        };
        assert_eq!(special(&cmd_v, true), Some(Special::Paste));
    }

    fn toggles() -> Vec<(CommandId, Vec<Stroke>)> {
        vec![(CommandId::OpenTerminal, parse("alt-m t").unwrap())]
    }

    fn route(r: &mut KeyRouter, p: KeyPress<'_>) -> Route {
        r.route(&p, |_, _| true, &toggles())
    }

    #[test]
    fn only_core_navigation_leaves_a_focused_terminal() {
        let mut r = KeyRouter::default();
        assert_eq!(
            route(&mut r, ctrl("p")),
            Route::Command(CommandId::QuickOpen)
        );
        let palette = KeyPress {
            shift: true,
            ..ctrl("p")
        };
        assert_eq!(
            route(&mut r, palette),
            Route::Command(CommandId::CommandPalette)
        );
        assert_eq!(
            route(&mut r, ctrl("pageup")),
            Route::Command(CommandId::PrevTab)
        );
        for owned in ["c", "f", "q", "v", "a", "tab"] {
            assert_eq!(route(&mut r, ctrl(owned)), Route::Terminal, "Ctrl+{owned}");
        }
        // An unavailable or rebound core command does not claim the key.
        assert_eq!(
            r.route(&ctrl("p"), |_, _| false, &toggles()),
            Route::Terminal
        );
    }

    #[test]
    fn the_toggle_chord_escapes_and_other_alt_m_chords_do_not() {
        let alt_m = KeyPress {
            alt: true,
            ..press("m")
        };
        let mut r = KeyRouter::default();
        assert_eq!(route(&mut r, alt_m), Route::Swallow);
        assert_eq!(
            route(&mut r, typed("t", "t")),
            Route::Command(CommandId::OpenTerminal)
        );
        // Alt+M B: B goes to the terminal and ends the chord, so a
        // following T is terminal input too.
        assert_eq!(route(&mut r, alt_m), Route::Swallow);
        assert_eq!(route(&mut r, typed("b", "b")), Route::Terminal);
        assert_eq!(route(&mut r, typed("t", "t")), Route::Terminal);
        // A modifier between the steps keeps the chord.
        assert_eq!(route(&mut r, alt_m), Route::Swallow);
        assert_eq!(route(&mut r, press("shift")), Route::Swallow);
        r.reset();
        assert_eq!(route(&mut r, typed("t", "t")), Route::Terminal, "reset");
    }
}

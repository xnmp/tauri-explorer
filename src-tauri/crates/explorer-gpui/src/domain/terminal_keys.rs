//! The integrated terminal's keyboard (#139): which keys a focused terminal
//! owns (`domain/terminal-keys.ts`, #249, #496, #608), and the bytes a key
//! press sends to the shell (what xterm.js writes for it).
//!
//! A focused terminal owns every key except a small allowlist: Quick Open,
//! the Command Palette, previous/next tab (Ctrl+PageUp/PageDown) and the
//! terminal-toggle chord itself. Everything else, Ctrl+C, Ctrl+F and other
//! Explorer chords included, reaches the terminal application.

use std::collections::BTreeMap;

use crate::domain::commands::CommandId;
use crate::domain::keybindings::{self, Stroke};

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

/// What a terminal-owned press does (`createTerminalKeyHandler`, then
/// xterm.js's own keyboard handling).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyAction {
    /// The primary clipboard modifier + C with a selection copies it and
    /// clears it instead of interrupting the shell (#374; Cmd on macOS,
    /// #403).
    Copy,
    /// The primary clipboard modifier + V pastes the clipboard's text
    /// (#374, #403).
    Paste,
    /// Shift+PageUp (1) / Shift+PageDown (-1) scroll the scrollback by a
    /// page less one line (xterm.js `PAGE_UP` / `PAGE_DOWN`); the shell
    /// never sees them.
    ScrollPage(i32),
    /// Bytes for the shell: a line-editing shortcut's sequence (#375,
    /// #404) or the key's own encoding.
    Write(Vec<u8>),
    /// Nothing reaches the shell (a bare modifier, a Cmd shortcut).
    Nothing,
}

/// Whether `press` holds only the platform's primary clipboard modifier:
/// Ctrl, but Cmd on macOS (#403).
fn primary_only(press: &KeyPress<'_>, mac: bool) -> bool {
    if mac {
        press.cmd && !press.ctrl && !press.alt && !press.shift
    } else {
        press.ctrl && !press.alt && !press.cmd && !press.shift
    }
}

/// A terminal-owned press, in the WebView's order: copy with a selection,
/// paste, the line-editing shortcuts in `shortcuts` (action id → WebView
/// binding, [`effective_line_shortcuts`]), scrollback paging, then the
/// key's xterm encoding.
pub fn key_action(
    press: &KeyPress<'_>,
    modes: Modes,
    mac: bool,
    meta: bool,
    has_selection: bool,
    shortcuts: &BTreeMap<String, String>,
) -> KeyAction {
    if primary_only(press, mac) && press.key == "c" && has_selection {
        return KeyAction::Copy;
    }
    if primary_only(press, mac) && press.key == "v" {
        return KeyAction::Paste;
    }
    if let Some(sequence) = line_editing(press, shortcuts, meta) {
        return KeyAction::Write(sequence.to_vec());
    }
    if press.shift && matches!(press.key, "pageup" | "pagedown") {
        return KeyAction::ScrollPage(if press.key == "pageup" { 1 } else { -1 });
    }
    // Where the WebView sees no `metaKey` (Super on Linux), xterm.js
    // types the key as if Super were not held.
    match encode(&as_webview_sees(press, meta), modes) {
        Some(bytes) => KeyAction::Write(bytes),
        None => KeyAction::Nothing,
    }
}

// ── Line-editing shortcuts (#375, #404) ─────────────────────────────────────

/// A shell line-editing action a key combo can be bound to
/// (`TERMINAL_LINE_ACTIONS`): the readline/emacs sequence bash, zsh, fish
/// and PSReadLine all understand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineAction {
    pub id: &'static str,
    pub label: &'static str,
    pub sequence: &'static [u8],
}

pub const LINE_ACTIONS: [LineAction; 8] = [
    LineAction {
        id: "beginningOfLine",
        label: "Beginning of line",
        sequence: b"\x01",
    },
    LineAction {
        id: "endOfLine",
        label: "End of line",
        sequence: b"\x05",
    },
    LineAction {
        id: "wordLeft",
        label: "Move word left",
        sequence: b"\x1bb",
    },
    LineAction {
        id: "wordRight",
        label: "Move word right",
        sequence: b"\x1bf",
    },
    LineAction {
        id: "deleteWordBackward",
        label: "Delete word backward",
        sequence: b"\x17",
    },
    LineAction {
        id: "killLineBackward",
        label: "Delete to line start",
        sequence: b"\x15",
    },
    LineAction {
        id: "killLineForward",
        label: "Delete to line end",
        sequence: b"\x0b",
    },
    LineAction {
        id: "clearScreen",
        label: "Clear screen",
        sequence: b"\x0c",
    },
];

/// The platform defaults (`defaultTerminalShortcuts`, #404): none off
/// macOS, where every key keeps its terminal meaning; on macOS Home/End and
/// Option+arrows, which zsh leaves unbound, move along the line.
pub fn default_line_shortcuts(mac: bool) -> BTreeMap<String, String> {
    if !mac {
        return BTreeMap::new();
    }
    [
        ("beginningOfLine", "Home"),
        ("endOfLine", "End"),
        ("wordLeft", "Alt+Left"),
        ("wordRight", "Alt+Right"),
    ]
    .into_iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect()
}

/// The defaults overlaid with the user's bindings
/// (`effectiveTerminalShortcuts`): a user's empty string disables a
/// default.
pub fn effective_line_shortcuts(
    user: &BTreeMap<String, String>,
    mac: bool,
) -> BTreeMap<String, String> {
    let mut map = default_line_shortcuts(mac);
    map.extend(user.iter().map(|(k, v)| (k.clone(), v.clone())));
    map
}

/// The binding Settings shows for `action` (`terminalBindingFor`): the
/// user's (an empty one: disabled), else the platform default, and whether
/// it is the default.
pub fn line_binding_for(
    action: &str,
    user: &BTreeMap<String, String>,
    mac: bool,
) -> (String, bool) {
    match user.get(action) {
        Some(binding) => (binding.clone(), false),
        None => (
            default_line_shortcuts(mac)
                .get(action)
                .cloned()
                .unwrap_or_default(),
            true,
        ),
    }
}

/// The sequence of the first action bound to `press`
/// (`resolveTerminalShortcut`). A binding is one WebView-spelled press
/// ("Alt+Backspace"); an empty, two-step or unparsable one is disabled.
pub fn line_editing(
    press: &KeyPress<'_>,
    shortcuts: &BTreeMap<String, String>,
    meta: bool,
) -> Option<&'static [u8]> {
    if press.is_modifier() {
        return None;
    }
    let stroke = as_webview_sees(press, meta).stroke();
    LINE_ACTIONS
        .iter()
        .find(|action| {
            shortcuts
                .get(action.id)
                .and_then(|b| keybindings::from_webview(b))
                .and_then(|keys| keybindings::parse(&keys))
                .is_some_and(|steps| steps.len() == 1 && webview_matches(&steps[0], &stroke))
        })
        .map(|action| action.sequence)
}

/// `matchesShortcut`: a "Ctrl" binding fires on exactly one of Ctrl or Cmd
/// (the recorder writes Cmd as "Ctrl"); an explicit Meta/Cmd needs Cmd,
/// with Ctrl exactly as written; neither refuses both. Shift, Alt and the
/// key match exactly.
fn webview_matches(binding: &Stroke, press: &Stroke) -> bool {
    let primary = if binding.cmd {
        press.cmd && press.ctrl == binding.ctrl
    } else if binding.ctrl {
        press.ctrl != press.cmd
    } else {
        !press.ctrl && !press.cmd
    };
    primary && binding.shift == press.shift && binding.alt == press.alt && binding.key == press.key
}

/// What a key pressed while recording a line-editing binding does
/// (`TerminalShortcutSettings.svelte`'s recorder, #404).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineRecord {
    /// A bare modifier: keep recording.
    Continue,
    /// Escape: stop, changing nothing.
    Cancel,
    /// Backspace or Delete alone: store an empty binding (the key keeps
    /// its native behaviour).
    Clear,
    /// Store this WebView-spelled binding.
    Bind(String),
}

/// The recorder's answer to one key press.
pub fn record_line_key(press: &KeyPress<'_>, meta: bool) -> LineRecord {
    if press.is_modifier() {
        return LineRecord::Continue;
    }
    if press.key == "escape" {
        return LineRecord::Cancel;
    }
    let plain = !press.ctrl && !press.alt && !press.cmd && !press.shift;
    if plain && matches!(press.key, "backspace" | "delete") {
        return LineRecord::Clear;
    }
    match webview_press(&as_webview_sees(press, meta)) {
        Some(binding) => LineRecord::Bind(binding),
        None => LineRecord::Continue,
    }
}

/// Whether this platform's WebView reports Cmd (macOS) or the Windows key
/// as `metaKey`. WebKitGTK never does for Super, so on Linux and the BSDs
/// a terminal line-editing binding neither records nor sees it.
pub const PLATFORM_META: bool = !cfg!(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
));

/// `press` as the WebView's key event carries it: without Cmd/Super where
/// the platform reports no `metaKey` (`meta` false).
fn as_webview_sees<'a>(press: &KeyPress<'a>, meta: bool) -> KeyPress<'a> {
    KeyPress {
        cmd: press.cmd && meta,
        ..*press
    }
}

/// `eventToShortcutString`: Cmd is "Ctrl", both are "Ctrl+Meta", in the
/// order Ctrl, Meta, Shift, Alt, then the key as it persists.
fn webview_press(press: &KeyPress<'_>) -> Option<String> {
    keybindings::recorded(press.ctrl, press.alt, press.shift, press.cmd, press.key)
        .map(|keys| keybindings::to_webview(&keys))
}

/// A stored binding as the recorder button shows it (`formatShortcut`).
pub fn line_binding_label(binding: &str) -> String {
    keybindings::from_webview(binding)
        .map(|keys| crate::domain::commands::shortcut_label(&keys))
        .unwrap_or_else(|| binding.to_string())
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
pub fn encode(press: &KeyPress<'_>, modes: Modes) -> Option<Vec<u8>> {
    if press.is_modifier() || press.cmd {
        return None;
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
        encode(&p, Modes::default())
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
            encode(&press("up"), app),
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

    fn act(p: KeyPress<'_>, mac: bool, selection: bool, user: &[(&str, &str)]) -> KeyAction {
        let user: BTreeMap<String, String> = user
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        key_action(
            &p,
            Modes::default(),
            mac,
            true,
            selection,
            &effective_line_shortcuts(&user, mac),
        )
    }

    /// #404: on macOS Home/End and Option+arrows default to readline
    /// motions; elsewhere they keep their native terminal bytes. A user's
    /// empty binding gives the key back.
    #[test]
    fn mac_home_end_and_option_arrows_are_readline_motions() {
        let alt_left = KeyPress {
            alt: true,
            ..press("left")
        };
        assert_eq!(
            act(press("home"), true, false, &[]),
            KeyAction::Write(vec![1])
        );
        assert_eq!(
            act(press("end"), true, false, &[]),
            KeyAction::Write(vec![5])
        );
        assert_eq!(
            act(alt_left, true, false, &[]),
            KeyAction::Write(b"\x1bb".to_vec())
        );
        assert_eq!(
            act(press("home"), false, false, &[]),
            KeyAction::Write(b"\x1b[H".to_vec()),
            "elsewhere the native key"
        );
        assert_eq!(
            act(press("home"), true, false, &[("beginningOfLine", "")]),
            KeyAction::Write(b"\x1b[H".to_vec()),
            "an empty binding disables the default"
        );
    }

    /// #375: a user's binding injects its action's readline sequence on
    /// every platform; two-step or unparsable bindings never match.
    #[test]
    fn user_line_editing_bindings_inject_their_sequence() {
        let alt_bs = KeyPress {
            alt: true,
            ..press("backspace")
        };
        assert_eq!(
            act(
                alt_bs,
                false,
                false,
                &[("deleteWordBackward", "Alt+Backspace")]
            ),
            KeyAction::Write(vec![0x17])
        );
        assert_eq!(
            act(alt_bs, false, false, &[]),
            KeyAction::Write(b"\x1b\x7f".to_vec()),
            "unbound: the key's own bytes"
        );
        let ctrl_shift_k = KeyPress {
            shift: true,
            key_char: Some("K"),
            ..ctrl("k")
        };
        assert_eq!(
            act(
                ctrl_shift_k,
                false,
                false,
                &[("killLineForward", "Ctrl+Shift+K")]
            ),
            KeyAction::Write(vec![0x0b])
        );
        assert_eq!(
            act(
                ctrl("k"),
                false,
                false,
                &[("killLineForward", "Ctrl+Shift+K")]
            ),
            KeyAction::Write(vec![0x0b]),
            "Ctrl+K is its own control byte, not the binding"
        );
        assert_eq!(
            act(press("f2"), false, false, &[("clearScreen", "Alt+M F2")]),
            KeyAction::Write(b"\x1bOQ".to_vec()),
            "a chord binding is disabled"
        );
        assert_eq!(
            act(press("f2"), false, false, &[("clearScreen", "Ctrl+Bogus")]),
            KeyAction::Write(b"\x1bOQ".to_vec())
        );
        assert_eq!(
            line_binding_for("wordLeft", &BTreeMap::new(), true),
            ("Alt+Left".to_string(), true)
        );
        let cleared: BTreeMap<String, String> = [("wordLeft".to_string(), String::new())].into();
        assert_eq!(
            line_binding_for("wordLeft", &cleared, true),
            (String::new(), false)
        );
        assert_eq!(
            line_binding_for("wordLeft", &BTreeMap::new(), false),
            (String::new(), true)
        );
    }

    #[test]
    fn the_recorder_binds_clears_cancels_and_waits_past_modifiers() {
        let alt_bs = KeyPress {
            alt: true,
            ..press("backspace")
        };
        assert_eq!(
            record_line_key(&alt_bs, true),
            LineRecord::Bind("Alt+Backspace".into())
        );
        assert_eq!(
            record_line_key(&press("backspace"), true),
            LineRecord::Clear
        );
        assert_eq!(record_line_key(&press("delete"), true), LineRecord::Clear);
        assert_eq!(record_line_key(&press("escape"), true), LineRecord::Cancel);
        assert_eq!(record_line_key(&press("shift"), true), LineRecord::Continue);
        assert_eq!(
            record_line_key(&press("home"), true),
            LineRecord::Bind("Home".into())
        );
        let ctrl_shift_k = KeyPress {
            shift: true,
            ..ctrl("k")
        };
        let LineRecord::Bind(b) = record_line_key(&ctrl_shift_k, true) else {
            panic!("bound");
        };
        // What it records, it matches.
        let user: BTreeMap<String, String> = [("killLineForward".to_string(), b)].into();
        assert_eq!(line_editing(&ctrl_shift_k, &user, true), Some(&b"\x0b"[..]));
        assert_eq!(line_binding_label("Alt+Left"), "Alt+\u{2190}");
        assert_eq!(line_binding_label("Ctrl+Bogus"), "Ctrl+Bogus");
    }

    /// TM review M1: the WebView records Cmd as "Ctrl" (both as
    /// "Ctrl+Meta"), in the order Ctrl, Meta, Shift, Alt, and a "Ctrl"
    /// binding fires on exactly one of Ctrl or Cmd, so one settings.json
    /// works in both apps.
    #[test]
    fn cmd_records_and_fires_as_the_webviews_ctrl() {
        let cmd_left = KeyPress {
            cmd: true,
            ..press("left")
        };
        let ctrl_left = KeyPress {
            ctrl: true,
            ..press("left")
        };
        let both = KeyPress {
            ctrl: true,
            ..cmd_left
        };
        assert_eq!(
            record_line_key(&cmd_left, true),
            LineRecord::Bind("Ctrl+Left".into())
        );
        assert_eq!(
            record_line_key(&both, true),
            LineRecord::Bind("Ctrl+Meta+Left".into())
        );
        let all = KeyPress {
            ctrl: true,
            cmd: true,
            shift: true,
            alt: true,
            ..press("k")
        };
        assert_eq!(
            record_line_key(&all, true),
            LineRecord::Bind("Ctrl+Meta+Shift+Alt+K".into())
        );
        let bound = |b: &str| -> BTreeMap<String, String> {
            [("beginningOfLine".to_string(), b.to_string())].into()
        };
        let fires = |p: &KeyPress<'_>, b: &str| line_editing(p, &bound(b), true).is_some();
        // A macOS Cmd+Left fires a stored "Ctrl+Left", through the whole
        // key path; so does Ctrl+Left, but not both held.
        assert_eq!(
            key_action(
                &cmd_left,
                Modes::default(),
                true,
                true,
                false,
                &bound("Ctrl+Left")
            ),
            KeyAction::Write(b"\x01".to_vec())
        );
        assert!(fires(&ctrl_left, "Ctrl+Left"));
        assert!(!fires(&both, "Ctrl+Left"));
        assert!(!fires(&press("left"), "Ctrl+Left"));
        // An explicit Meta needs Cmd, with Ctrl exactly as written.
        assert!(fires(&both, "Ctrl+Meta+Left"));
        assert!(!fires(&cmd_left, "Ctrl+Meta+Left"));
        assert!(fires(&cmd_left, "Meta+Left"));
        assert!(fires(&cmd_left, "Cmd+Left"));
        assert!(!fires(&both, "Meta+Left"));
        assert!(!fires(&ctrl_left, "Meta+Left"));
        // A binding without Ctrl or Meta refuses either.
        assert!(!fires(&cmd_left, "Left"));
        assert!(fires(&press("left"), "Left"));
    }

    /// TM review round 2: on Linux the WebView never sees Super (WebKitGTK
    /// sets no `metaKey`), so Super+K records as "K" and Super never makes
    /// a "Ctrl" binding fire; macOS Cmd and the Windows key still count as
    /// "Ctrl" (`meta`: the platform reports them).
    #[test]
    fn linux_super_is_not_the_webviews_ctrl() {
        let super_k = KeyPress {
            cmd: true,
            ..press("k")
        };
        assert_eq!(
            record_line_key(&super_k, false),
            LineRecord::Bind("K".into())
        );
        assert_eq!(
            record_line_key(&super_k, true),
            LineRecord::Bind("Ctrl+K".into())
        );
        let bound = |b: &str| -> BTreeMap<String, String> {
            [("killLineForward".to_string(), b.to_string())].into()
        };
        assert_eq!(line_editing(&super_k, &bound("Ctrl+K"), false), None);
        assert_eq!(
            line_editing(&super_k, &bound("Ctrl+K"), true),
            Some(&b"\x0b"[..])
        );
        // As the WebView, Super+K on Linux is K.
        assert_eq!(
            line_editing(&super_k, &bound("K"), false),
            Some(&b"\x0b"[..])
        );
        let ctrl_super_k = KeyPress {
            ctrl: true,
            ..super_k
        };
        assert_eq!(
            record_line_key(&ctrl_super_k, false),
            LineRecord::Bind("Ctrl+K".into())
        );
        // The platform flag: Linux and the BSDs report no meta.
        assert_eq!(
            PLATFORM_META,
            !cfg!(any(
                target_os = "linux",
                target_os = "freebsd",
                target_os = "openbsd",
                target_os = "netbsd",
                target_os = "dragonfly"
            ))
        );
    }

    /// TM review round 2, item 3: where the WebView sees no `metaKey`
    /// (Super on Linux), xterm.js types the key, so Super+A types "a" and
    /// Super+Left moves as Left; where it does (macOS Cmd, the Windows key),
    /// the press sends nothing.
    #[test]
    fn linux_super_types_the_key_as_xterm_js_does() {
        let none = BTreeMap::new();
        let super_ = |p: KeyPress<'static>| KeyPress { cmd: true, ..p };
        let act =
            |p: &KeyPress<'_>, meta| key_action(p, Modes::default(), false, meta, false, &none);
        assert_eq!(
            act(&super_(typed("a", "a")), false),
            KeyAction::Write(b"a".to_vec())
        );
        assert_eq!(
            act(&super_(press("left")), false),
            KeyAction::Write(b"\x1b[D".to_vec())
        );
        assert_eq!(act(&super_(typed("a", "a")), true), KeyAction::Nothing);
        assert_eq!(act(&super_(press("left")), true), KeyAction::Nothing);
    }

    /// TM review L2 (round 2): GPUI's real press for Shift+/ is `?` without
    /// Shift (and `!` for Shift+1); it records as the WebView's "Shift+?"
    /// ("Shift+1") and a stored WebView binding fires on it.
    #[test]
    fn shifted_punctuation_records_as_the_typed_character() {
        let typed_press = |key: &'static str| KeyPress {
            key_char: Some(key),
            ..press(key)
        };
        for (p, webview) in [
            (typed_press("?"), "Shift+?"),
            (typed_press("!"), "Shift+1"),
            (
                KeyPress {
                    ctrl: true,
                    ..typed_press("?")
                },
                "Ctrl+Shift+?",
            ),
            (
                KeyPress {
                    ctrl: true,
                    alt: true,
                    ..typed_press("?")
                },
                "Ctrl+Shift+Alt+?",
            ),
        ] {
            assert_eq!(
                record_line_key(&p, true),
                LineRecord::Bind(webview.into()),
                "{webview}"
            );
            let user: BTreeMap<String, String> =
                [("killLineForward".to_string(), webview.to_string())].into();
            assert_eq!(
                line_editing(&p, &user, true),
                Some(&b"\x0b"[..]),
                "{webview} fires"
            );
        }
        // Shift+? is not plain ?, nor Ctrl+?.
        let user: BTreeMap<String, String> =
            [("killLineForward".to_string(), "Shift+?".to_string())].into();
        let ctrl_q = KeyPress {
            ctrl: true,
            ..typed_press("?")
        };
        assert_eq!(line_editing(&ctrl_q, &user, true), None);
        assert_eq!(line_editing(&typed_press("/"), &user, true), None);
    }

    /// #374, #403: the primary clipboard modifier + C copies only with a
    /// selection (otherwise SIGINT); + V always pastes. Shift+PageUp pages
    /// the scrollback instead of reaching the shell.
    #[test]
    fn copy_needs_a_selection_paste_and_paging_never_reach_the_shell() {
        assert_eq!(act(ctrl("c"), false, true, &[]), KeyAction::Copy);
        assert_eq!(act(ctrl("c"), false, false, &[]), KeyAction::Write(vec![3]));
        let cmd_c = KeyPress {
            cmd: true,
            ..press("c")
        };
        assert_eq!(
            act(cmd_c, true, true, &[]),
            KeyAction::Copy,
            "Cmd+C on macOS"
        );
        assert_eq!(
            act(ctrl("c"), true, true, &[]),
            KeyAction::Write(vec![3]),
            "Ctrl+C on macOS still interrupts"
        );
        let ctrl_shift_c = KeyPress {
            shift: true,
            ..ctrl("c")
        };
        assert_ne!(act(ctrl_shift_c, false, true, &[]), KeyAction::Copy);
        assert_eq!(act(ctrl("v"), false, false, &[]), KeyAction::Paste);
        assert_eq!(act(cmd_c, false, true, &[]), KeyAction::Nothing);
        let shift = |k| KeyPress {
            shift: true,
            ..press(k)
        };
        assert_eq!(
            act(shift("pageup"), false, false, &[]),
            KeyAction::ScrollPage(1)
        );
        assert_eq!(
            act(shift("pagedown"), false, false, &[]),
            KeyAction::ScrollPage(-1)
        );
        assert_eq!(
            act(press("pageup"), false, false, &[]),
            KeyAction::Write(b"\x1b[5~".to_vec())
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
        assert_eq!(
            act(ctrl("v"), true, false, &[]),
            KeyAction::Write(vec![0x16]),
            "Cmd+V on macOS"
        );
        let cmd_v = KeyPress {
            cmd: true,
            ..press("v")
        };
        assert_eq!(act(cmd_v, true, false, &[]), KeyAction::Paste);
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

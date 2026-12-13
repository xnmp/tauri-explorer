//! The window's surface keys, ahead of command matching
//! (`window-keys.ts` `resolveWindowKey`, run by `window-keyboard.ts`).
//!
//! The WebView resolves a few keys before any command binding: native
//! button activation, the terminal's keys, Escape in a dialog, the rename
//! box, a chord, then Ctrl+F, Escape with the filter open, and Ctrl+J,
//! Ctrl+, and Ctrl+\. The shell already gives the first ones an owner of
//! its own: keyed buttons (Enter/Space), the terminal's interceptor, each
//! dialog's Escape and GPUI's chord matching. The rest are resolved here,
//! so a user binding on the same keys does not take them unless it is a
//! chord starting with them (FP-K1): Ctrl+F opens the filter even after
//! Filter Current Directory is rebound and does nothing while it is open,
//! and Escape outside a text field closes an open filter, whatever Clear
//! Selection's `when` says.

/// What the focused element and the window are doing when a key arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KeyScope {
    /// A text field holds the keyboard (`input`): it keeps Escape.
    pub input: bool,
    /// That field is the rename box (`exclusiveField`): every key is its
    /// own, a chord's included.
    pub exclusive_field: bool,
    /// The terminal holds the keyboard: its keys are the shell's.
    pub terminal: bool,
    /// A dialog or picker is open (`modal`): Escape closes it instead.
    pub modal: bool,
    /// A chord's first step was taken: its next key is the chord's.
    pub chord_pending: bool,
    /// The key starts a bound chord (`matchesAnyChordPrefix`): the chord
    /// takes it over a surface key.
    pub chord_prefix: bool,
    /// The active pane's filter bar is open (`filterOpen`).
    pub filter_open: bool,
}

/// A key as GPUI names it, with its modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WindowKey<'a> {
    pub key: &'a str,
    pub ctrl: bool,
    /// Cmd, or Super off macOS (`metaKey`).
    pub platform: bool,
    pub alt: bool,
    pub shift: bool,
}

impl<'a> WindowKey<'a> {
    /// `key` with no modifier.
    pub fn plain(key: &'a str) -> Self {
        WindowKey {
            key,
            ..Self::default()
        }
    }

    /// `key` with Ctrl.
    pub fn ctrl(key: &'a str) -> Self {
        WindowKey {
            key,
            ctrl: true,
            ..Self::default()
        }
    }

    fn primary(&self) -> bool {
        self.ctrl || self.platform
    }
}

/// A surface key the shell resolves itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceKey {
    /// `"close-filter"`.
    CloseFilter,
    /// `"open-filter"`: opens the filter unless it is open already.
    OpenFilter,
    /// `"open-jobs"`.
    OpenJobs,
    /// `"open-settings"`.
    OpenSettings,
    /// `"toggle-dual-pane"`.
    ToggleDualPane,
}

/// Keys a focused text field keeps under any modifier (`FIELD_EDITING_KEYS`).
const FIELD_EDITING_KEYS: &[&str] = &[
    "left",
    "right",
    "up",
    "down",
    "home",
    "end",
    "backspace",
    "delete",
    "insert",
    "enter",
    "space",
];

/// Ctrl/Cmd clipboard, select-all and undo/redo letters
/// (`FIELD_EDITING_LETTERS`).
const FIELD_EDITING_LETTERS: &[&str] = &["a", "c", "v", "x", "y", "z"];

/// Whether `key` pressed in a focused text field is a window shortcut
/// rather than the field's (`isWindowShortcutInField`): only with Ctrl or
/// Cmd, never Ctrl+Alt without Cmd (AltGr), never the field's editing keys
/// and letters; Ctrl+Page Up/Down are tab navigation.
pub fn window_shortcut_in_field(key: WindowKey) -> bool {
    if !key.primary() || (key.ctrl && key.alt && !key.platform) {
        return false;
    }
    if FIELD_EDITING_KEYS.contains(&key.key) {
        return false;
    }
    !FIELD_EDITING_LETTERS.contains(&key.key.to_ascii_lowercase().as_str())
}

/// The surface action for `key`, in `resolveWindowKey`'s order; `None`
/// leaves the key to the bindings.
pub fn surface_key(key: WindowKey, scope: KeyScope) -> Option<SurfaceKey> {
    if scope.terminal {
        return None;
    }
    if key.key == "escape" && scope.modal {
        return None; // "close-dialogs": the dialog's own Escape.
    }
    if scope.input && scope.exclusive_field && !scope.modal {
        return None; // the rename box keeps every key
    }
    let field_shortcut = scope.input && window_shortcut_in_field(key);
    let chord = scope.chord_pending || scope.chord_prefix;
    if chord && !scope.modal && (!scope.input || scope.chord_pending || field_shortcut) {
        return None; // "command": the chord's
    }
    let primary = key.primary();
    // Repeated Ctrl+F is consumed even inside the filter field.
    if key.key.eq_ignore_ascii_case("f") && primary && !key.shift && !key.alt && !scope.modal {
        return Some(SurfaceKey::OpenFilter);
    }
    if key.key == "escape" && !scope.input && scope.filter_open {
        return Some(SurfaceKey::CloseFilter);
    }
    if (scope.input && !field_shortcut) || scope.modal || !primary {
        return None;
    }
    match key.key {
        "j" if !key.shift => Some(SurfaceKey::OpenJobs),
        "," if !key.shift => Some(SurfaceKey::OpenSettings),
        "\\" | "|" => Some(SurfaceKey::ToggleDualPane),
        _ => None,
    }
}

/// Whether the key after a pending chord prefix is swallowed because it
/// continues no binding (`window-keyboard.ts`: with a chord pending and no
/// matching command the key is `preventDefault`ed; `resolveWindowKey`: a
/// prefix a field yielded owns the field's next key, VSCode's behaviour).
/// GPUI would otherwise replay the prefix and deliver the key, typing it
/// or starting a type-ahead. The terminal routes its own keys, a dialog
/// gets the key itself (the WebView cancels the chord there), the rename
/// box keeps every key, and a bare modifier keeps the chord waiting.
pub fn swallows_unmatched_suffix(scope: KeyScope, continues: bool, modifier: bool) -> bool {
    scope.chord_pending
        && !continues
        && !modifier
        && !scope.terminal
        && !scope.modal
        && !(scope.input && scope.exclusive_field)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> KeyScope {
        KeyScope {
            filter_open: true,
            ..KeyScope::default()
        }
    }

    fn field() -> KeyScope {
        KeyScope {
            input: true,
            ..KeyScope::default()
        }
    }

    const ESC: WindowKey<'static> = WindowKey {
        key: "escape",
        ctrl: false,
        platform: false,
        alt: false,
        shift: false,
    };

    #[test]
    fn escape_outside_a_field_closes_an_open_filter() {
        assert_eq!(surface_key(ESC, list()), Some(SurfaceKey::CloseFilter));
    }

    #[test]
    fn escape_closes_nothing_without_an_open_filter() {
        let closed = KeyScope {
            filter_open: false,
            ..list()
        };
        assert_eq!(surface_key(ESC, closed), None);
    }

    #[test]
    fn a_field_the_terminal_a_dialog_and_a_chord_keep_escape() {
        for scope in [
            KeyScope {
                input: true,
                ..list()
            },
            KeyScope {
                terminal: true,
                ..list()
            },
            KeyScope {
                modal: true,
                ..list()
            },
            KeyScope {
                chord_pending: true,
                ..list()
            },
        ] {
            assert_eq!(surface_key(ESC, scope), None, "{scope:?}");
        }
    }

    /// FP-K1: Ctrl+F (or Cmd+F) is the filter's from the list and from any
    /// field, the filter's own included, whatever it is bound to; Shift
    /// (content search) and Alt leave it, as do a dialog and the terminal.
    #[test]
    fn ctrl_f_opens_the_filter_from_the_list_and_every_field() {
        let cmd_f = WindowKey {
            platform: true,
            ..WindowKey::plain("f")
        };
        for scope in [KeyScope::default(), list(), field()] {
            for key in [WindowKey::ctrl("f"), cmd_f] {
                assert_eq!(
                    surface_key(key, scope),
                    Some(SurfaceKey::OpenFilter),
                    "{scope:?}"
                );
            }
        }
        let shifted = WindowKey {
            shift: true,
            ..WindowKey::ctrl("f")
        };
        let alt = WindowKey {
            alt: true,
            ..WindowKey::ctrl("f")
        };
        assert_eq!(surface_key(shifted, list()), None);
        assert_eq!(surface_key(alt, list()), None);
        assert_eq!(surface_key(WindowKey::plain("f"), list()), None);
        for scope in [
            KeyScope {
                modal: true,
                ..list()
            },
            KeyScope {
                terminal: true,
                ..list()
            },
            KeyScope {
                exclusive_field: true,
                ..field()
            },
        ] {
            assert_eq!(surface_key(WindowKey::ctrl("f"), scope), None, "{scope:?}");
        }
    }

    /// FP-K1: Ctrl+J, Ctrl+, and Ctrl+\ win over a user binding that is
    /// not a chord, from the list and from a field (they are no editing
    /// keys there); a chord starting with them takes them.
    #[test]
    fn jobs_settings_and_dual_pane_keys_win_unless_a_chord_starts_with_them() {
        let cases = [
            ("j", SurfaceKey::OpenJobs),
            (",", SurfaceKey::OpenSettings),
            ("\\", SurfaceKey::ToggleDualPane),
        ];
        for (key, action) in cases {
            for scope in [KeyScope::default(), field()] {
                assert_eq!(surface_key(WindowKey::ctrl(key), scope), Some(action));
            }
            let prefix = KeyScope {
                chord_prefix: true,
                ..KeyScope::default()
            };
            assert_eq!(surface_key(WindowKey::ctrl(key), prefix), None, "{key}");
            assert_eq!(
                surface_key(WindowKey::plain(key), KeyScope::default()),
                None
            );
            let modal = KeyScope {
                modal: true,
                ..KeyScope::default()
            };
            assert_eq!(surface_key(WindowKey::ctrl(key), modal), None);
        }
        let shift_backslash = WindowKey {
            shift: true,
            ..WindowKey::ctrl("\\")
        };
        assert_eq!(
            surface_key(shift_backslash, KeyScope::default()),
            Some(SurfaceKey::ToggleDualPane)
        );
        let shift_j = WindowKey {
            shift: true,
            ..WindowKey::ctrl("j")
        };
        assert_eq!(surface_key(shift_j, KeyScope::default()), None);
    }

    /// A chord prefix a field yields (Ctrl+K) is the chord's, and so is a
    /// key after a pending prefix; Ctrl+F's prefix chord likewise.
    #[test]
    fn a_chord_takes_the_surface_keys() {
        let prefix = KeyScope {
            chord_prefix: true,
            ..list()
        };
        assert_eq!(surface_key(WindowKey::ctrl("f"), prefix), None);
        let in_field = KeyScope {
            chord_prefix: true,
            ..field()
        };
        assert_eq!(surface_key(WindowKey::ctrl("f"), in_field), None);
        // An editing letter in a field stays the field's, even as a prefix.
        assert_eq!(surface_key(WindowKey::ctrl("a"), in_field), None);
    }

    #[test]
    fn field_shortcuts_follow_the_webview() {
        assert!(window_shortcut_in_field(WindowKey::ctrl("j")));
        assert!(window_shortcut_in_field(WindowKey::ctrl("pagedown")));
        for key in ["a", "c", "v", "x", "y", "z", "left", "backspace", "space"] {
            assert!(!window_shortcut_in_field(WindowKey::ctrl(key)), "{key}");
        }
        assert!(!window_shortcut_in_field(WindowKey::plain("j")));
        let altgr = WindowKey {
            alt: true,
            ..WindowKey::ctrl("j")
        };
        assert!(!window_shortcut_in_field(altgr));
    }

    #[test]
    fn a_pending_chords_unmatched_key_is_swallowed_in_the_list_and_fields() {
        let pending = KeyScope {
            chord_pending: true,
            ..KeyScope::default()
        };
        let field = KeyScope {
            input: true,
            ..pending
        };
        assert!(swallows_unmatched_suffix(pending, false, false));
        assert!(swallows_unmatched_suffix(field, false, false));
        // A key that continues a binding, a bare modifier, or no chord.
        assert!(!swallows_unmatched_suffix(pending, true, false));
        assert!(!swallows_unmatched_suffix(pending, false, true));
        assert!(!swallows_unmatched_suffix(
            KeyScope::default(),
            false,
            false
        ));
        // The rename box, the terminal and a dialog keep the key.
        for scope in [
            KeyScope {
                exclusive_field: true,
                ..field
            },
            KeyScope {
                terminal: true,
                ..pending
            },
            KeyScope {
                modal: true,
                ..pending
            },
        ] {
            assert!(!swallows_unmatched_suffix(scope, false, false), "{scope:?}");
        }
    }

    #[test]
    fn other_keys_are_left_to_the_bindings() {
        for key in ["enter", "f", "", "escapes", "Escape", "k", "p"] {
            assert_eq!(surface_key(WindowKey::plain(key), list()), None, "{key:?}");
        }
        for key in ["k", "p", "t", "w"] {
            assert_eq!(surface_key(WindowKey::ctrl(key), list()), None, "{key:?}");
        }
    }
}

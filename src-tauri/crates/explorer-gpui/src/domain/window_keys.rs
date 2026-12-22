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

impl KeyScope {
    /// The terminal, a dialog or the rename box takes every key itself.
    fn keeps_its_keys(&self) -> bool {
        self.terminal || self.modal || (self.input && self.exclusive_field)
    }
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

/// The surface action for `key`, in `resolveWindowKey`'s order; `None`
/// leaves the key to the bindings, or to the terminal, dialog, rename box
/// or chord that has it.
pub fn surface_key(key: WindowKey, scope: KeyScope) -> Option<SurfaceKey> {
    if scope.keeps_its_keys() || scope.chord_pending || scope.chord_prefix {
        return None;
    }
    if key.key == "escape" {
        return (!scope.input && scope.filter_open).then_some(SurfaceKey::CloseFilter);
    }
    if !(key.ctrl || key.platform) {
        return None;
    }
    // Ctrl+Alt without Cmd is AltGr, which types `\` and `|` on some
    // layouts (`isWindowShortcutInField`).
    let typed = scope.input && key.ctrl && key.alt && !key.platform;
    match key.key {
        // Repeated Ctrl+F is consumed even inside the filter field.
        "f" | "F" if !key.shift && !key.alt => Some(SurfaceKey::OpenFilter),
        _ if typed => None,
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
    scope.chord_pending && !continues && !modifier && !scope.keeps_its_keys()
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

    /// AltGr (Ctrl+Alt) types `\` and `|` in a field on some layouts, so
    /// the field keeps it; Cmd with it is a shortcut, as is the list's.
    #[test]
    fn altgr_in_a_field_types_and_runs_nothing() {
        let altgr = |key| WindowKey {
            alt: true,
            ..WindowKey::ctrl(key)
        };
        for key in ["\\", "|", "j", ","] {
            assert_eq!(surface_key(altgr(key), field()), None, "{key}");
            let cmd = WindowKey {
                platform: true,
                ..altgr(key)
            };
            assert!(surface_key(cmd, field()).is_some(), "cmd {key}");
            assert!(surface_key(altgr(key), KeyScope::default()).is_some());
        }
    }

    /// The field's editing keys and letters stay its own.
    #[test]
    fn editing_keys_in_a_field_are_never_surface_keys() {
        for key in ["a", "c", "v", "x", "y", "z", "left", "backspace", "space"] {
            assert_eq!(surface_key(WindowKey::ctrl(key), field()), None, "{key}");
        }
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

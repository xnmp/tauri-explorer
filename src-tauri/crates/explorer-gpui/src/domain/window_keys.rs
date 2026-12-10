//! The window's surface keys, ahead of command matching
//! (`window-keys.ts` `resolveWindowKey`, run by `window-keyboard.ts`).
//!
//! The WebView resolves a few keys before any command binding: native
//! button activation, the terminal's keys, Escape in a dialog, a pending
//! chord, Ctrl+F, Escape with the filter open, then Ctrl+J, Ctrl+, and
//! Ctrl+\. The shell already gives most of them an owner of its own:
//! keyed buttons (Enter/Space), the terminal's interceptor, each dialog's
//! Escape, GPUI's pending-chord matching, Filter Current Directory's Ctrl+F
//! binding and `commands::ALT_SHORTCUTS` for the last three. What is left
//! is the one surface key no command stands for: Escape outside a text
//! field closes an open filter, whatever Clear Selection's `when` says,
//! and before it runs.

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
    /// The active pane's filter bar is open (`filterOpen`).
    pub filter_open: bool,
}

/// A surface key the shell resolves itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceKey {
    /// `"close-filter"`.
    CloseFilter,
}

/// The surface action for `key` (GPUI's key name, any modifiers), in
/// `resolveWindowKey`'s order; `None` leaves the key to the bindings.
pub fn surface_key(key: &str, scope: KeyScope) -> Option<SurfaceKey> {
    if scope.terminal {
        return None;
    }
    if key == "escape" && scope.modal {
        return None; // "close-dialogs": the dialog's own Escape.
    }
    if scope.chord_pending && !scope.modal && !scope.input {
        return None; // "command": the chord's next step.
    }
    (key == "escape" && !scope.input && scope.filter_open).then_some(SurfaceKey::CloseFilter)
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

    #[test]
    fn escape_outside_a_field_closes_an_open_filter() {
        assert_eq!(surface_key("escape", list()), Some(SurfaceKey::CloseFilter));
    }

    #[test]
    fn escape_closes_nothing_without_an_open_filter() {
        let closed = KeyScope {
            filter_open: false,
            ..list()
        };
        assert_eq!(surface_key("escape", closed), None);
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
            assert_eq!(surface_key("escape", scope), None, "{scope:?}");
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
        for key in ["enter", "f", "", "escapes", "Escape"] {
            assert_eq!(surface_key(key, list()), None, "{key:?}");
        }
    }
}

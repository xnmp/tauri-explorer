//! How a focused `<button>` takes Enter and Space: HTML's activation
//! behaviour as Chromium and WebKit run it (`HTMLButtonElement`'s default
//! event handler). Enter presses on the key's press, so a held Enter presses
//! again with each auto-repeat. Space only arms the button on its press and
//! presses once on its release, so a held Space presses once. Either key is
//! the button's: it never reaches the page behind it.
//!
//! A button that loses focus is disarmed (the element leaves `:active`), so
//! a Space released after focus left and came back presses nothing.
//!
//! Pure: [`ButtonKeys`] remembers which button Space armed (any identity the
//! shell picks, a focus handle or an index); the shell feeds it the focused
//! button's keys, and on each frame which button holds focus
//! ([`ButtonKeys::focus`]), and acts on the outcome.

/// What a key does on a focused button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyOutcome {
    /// Press the button now.
    Press,
    /// The button's key, with nothing to do yet (Space's press, a repeat).
    Consume,
    /// Not the button's: the key goes on.
    Pass,
}

/// The Space a button is armed by, if any, and whether the window was
/// active when the shell last said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonKeys<T> {
    armed: Option<T>,
    active: bool,
}

impl<T> Default for ButtonKeys<T> {
    fn default() -> Self {
        Self {
            armed: None,
            active: false,
        }
    }
}

impl<T: PartialEq> ButtonKeys<T> {
    fn disarmed(self) -> Self {
        Self {
            armed: None,
            active: self.active,
        }
    }

    /// A key press on focused `button`. `modified`: a modifier the site
    /// leaves to shortcuts is held; `held`: an auto-repeat.
    pub fn key_down(self, button: T, key: &str, modified: bool, held: bool) -> (Self, KeyOutcome) {
        match key {
            _ if modified => (self.disarmed(), KeyOutcome::Pass),
            "enter" => (self, KeyOutcome::Press),
            "space" if held => (self, KeyOutcome::Consume),
            "space" => (
                Self {
                    armed: Some(button),
                    active: self.active,
                },
                KeyOutcome::Consume,
            ),
            _ => (self.disarmed(), KeyOutcome::Pass),
        }
    }

    /// The focus as the frame finds it: an armed button that no longer
    /// holds it (`focused` says it does not) was blurred, and is disarmed.
    /// The shell calls this on every frame, before any key reaches it, so
    /// a blur and a return between two key events still disarm.
    pub fn focus(self, focused: impl FnOnce(&T) -> bool) -> Self {
        match self.armed {
            Some(ref button) if !focused(button) => self.disarmed(),
            _ => self,
        }
    }

    /// The window's activation as the frame finds it: going inactive
    /// disarms (Space's release goes to another window). Only the change
    /// counts: a window that never was active keeps its keys.
    pub fn activation(self, active: bool) -> Self {
        let armed = if self.active && !active {
            None
        } else {
            self.armed
        };
        Self { armed, active }
    }

    /// A key release on focused `button`: Space's release presses the
    /// button Space armed, once.
    pub fn key_up(self, button: T, key: &str) -> (Self, KeyOutcome) {
        if key != "space" {
            return (self, KeyOutcome::Pass);
        }
        if self.armed.as_ref() == Some(&button) {
            (self.disarmed(), KeyOutcome::Press)
        } else {
            (self.disarmed(), KeyOutcome::Pass)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn down(k: ButtonKeys<u8>, b: u8, key: &str, held: bool) -> (ButtonKeys<u8>, KeyOutcome) {
        k.key_down(b, key, false, held)
    }

    #[test]
    fn enter_presses_on_each_press_and_repeat() {
        let (k, o) = down(ButtonKeys::default(), 1, "enter", false);
        assert_eq!(o, KeyOutcome::Press);
        let (k, o) = down(k, 1, "enter", true);
        assert_eq!(o, KeyOutcome::Press);
        assert_eq!(k.key_up(1, "enter").1, KeyOutcome::Pass);
    }

    #[test]
    fn a_held_space_presses_once_on_release() {
        let (k, o) = down(ButtonKeys::default(), 1, "space", false);
        assert_eq!(o, KeyOutcome::Consume);
        let (k, o) = down(k, 1, "space", true);
        assert_eq!(o, KeyOutcome::Consume);
        let (k, o) = down(k, 1, "space", true);
        assert_eq!(o, KeyOutcome::Consume);
        let (k, o) = k.key_up(1, "space");
        assert_eq!(o, KeyOutcome::Press);
        assert_eq!(k.key_up(1, "space").1, KeyOutcome::Pass, "only once");
    }

    #[test]
    fn a_space_release_presses_only_the_button_it_armed() {
        let (k, _) = down(ButtonKeys::default(), 1, "space", false);
        assert_eq!(k.key_up(2, "space").1, KeyOutcome::Pass);
        assert_eq!(ButtonKeys::default().key_up(1, "space").1, KeyOutcome::Pass);
    }

    #[test]
    fn enter_during_a_held_space_keeps_it_armed() {
        let (k, _) = down(ButtonKeys::default(), 1, "space", false);
        let (k, o) = down(k, 1, "enter", false);
        assert_eq!(o, KeyOutcome::Press);
        let (k, _) = k.key_up(1, "enter");
        assert_eq!(k.key_up(1, "space").1, KeyOutcome::Press);
    }

    #[test]
    fn a_blur_disarms_and_a_focused_button_stays_armed() {
        let (k, _) = down(ButtonKeys::default(), 1, "space", false);
        let k = k.focus(|b| *b == 1);
        assert_eq!(
            k.clone().key_up(1, "space").1,
            KeyOutcome::Press,
            "still focused"
        );
        // Focus left (and came back before the release): no press.
        let k = k.focus(|_| false);
        assert_eq!(k.key_up(1, "space").1, KeyOutcome::Pass);
        // Nothing armed: a frame asks nothing.
        let k: ButtonKeys<u8> = ButtonKeys::default().focus(|_| unreachable!());
        assert_eq!(k, ButtonKeys::default());
    }

    #[test]
    fn the_window_going_inactive_disarms() {
        let k = ButtonKeys::default().activation(true);
        let (k, _) = down(k, 1, "space", false);
        let k = k.activation(true);
        assert_eq!(
            k.clone().key_up(1, "space").1,
            KeyOutcome::Press,
            "still active"
        );
        let k = k.activation(false).activation(true);
        assert_eq!(k.key_up(1, "space").1, KeyOutcome::Pass, "went inactive");
        // A window that never was active (a test's) keeps its keys.
        let (k, _) = down(ButtonKeys::default().activation(false), 1, "space", false);
        assert_eq!(k.activation(false).key_up(1, "space").1, KeyOutcome::Press);
    }

    #[test]
    fn another_key_or_a_chord_disarms_and_passes() {
        let (k, _) = down(ButtonKeys::default(), 1, "space", false);
        let (k, o) = down(k, 1, "tab", false);
        assert_eq!(o, KeyOutcome::Pass);
        assert_eq!(k.key_up(1, "space").1, KeyOutcome::Pass);
        let (k, _) = down(ButtonKeys::default(), 1, "space", false);
        let (k, o) = k.key_down(1, "enter", true, false);
        assert_eq!(o, KeyOutcome::Pass);
        assert_eq!(k.key_up(1, "space").1, KeyOutcome::Pass);
        assert_eq!(
            down(ButtonKeys::default(), 1, "", false).1,
            KeyOutcome::Pass
        );
    }
}

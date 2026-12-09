//! How a focused `<button>` takes Enter and Space: HTML's activation
//! behaviour as Chromium and WebKit run it (`HTMLButtonElement`'s default
//! event handler). Enter presses on the key's press, so a held Enter presses
//! again with each auto-repeat. Space only arms the button on its press and
//! presses once on its release, so a held Space presses once. Either key is
//! the button's: it never reaches the page behind it.
//!
//! Pure: [`ButtonKeys`] remembers which button Space armed (any identity the
//! shell picks, a focus handle or an index); the shell feeds it the focused
//! button's keys and acts on the outcome.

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

/// The Space a button is armed by, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonKeys<T> {
    armed: Option<T>,
}

impl<T> Default for ButtonKeys<T> {
    fn default() -> Self {
        Self { armed: None }
    }
}

impl<T: PartialEq> ButtonKeys<T> {
    /// A key press on focused `button`. `modified`: a modifier the site
    /// leaves to shortcuts is held; `held`: an auto-repeat.
    pub fn key_down(self, button: T, key: &str, modified: bool, held: bool) -> (Self, KeyOutcome) {
        match key {
            _ if modified => (Self::default(), KeyOutcome::Pass),
            "enter" => (self, KeyOutcome::Press),
            "space" if held => (self, KeyOutcome::Consume),
            "space" => (
                Self {
                    armed: Some(button),
                },
                KeyOutcome::Consume,
            ),
            _ => (Self::default(), KeyOutcome::Pass),
        }
    }

    /// A key release on focused `button`: Space's release presses the
    /// button Space armed, once.
    pub fn key_up(self, button: T, key: &str) -> (Self, KeyOutcome) {
        if key != "space" {
            return (self, KeyOutcome::Pass);
        }
        if self.armed == Some(button) {
            (Self::default(), KeyOutcome::Press)
        } else {
            (Self::default(), KeyOutcome::Pass)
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

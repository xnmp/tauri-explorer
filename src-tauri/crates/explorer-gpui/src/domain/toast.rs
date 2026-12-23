//! Toasts and the notice banner (`state/toast.svelte.ts`,
//! `ToastOverlay.svelte`, `CrashNotice.svelte`, spec § 11): which toasts
//! show, for how long, how they read and in which colours.

use crate::domain::theme::{Rgba, ThemeTokens};

/// `ToastType`, with the clipboard's Cut flag (`isCut`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
    /// Copy or Cut to the clipboard: accent, or caution for a Cut.
    Clipboard {
        cut: bool,
    },
    /// Work still running whose outcome arrives as its own toast later
    /// (#596): its own type, so ordinary toasts never replace it, and
    /// retired explicitly.
    Progress,
}

impl ToastKind {
    /// `DEFAULT_DURATIONS`, in milliseconds.
    pub fn duration_ms(self) -> u64 {
        match self {
            ToastKind::Success => 1500,
            ToastKind::Info | ToastKind::Error | ToastKind::Clipboard { .. } => 3000,
            // Only the backstop for work that never settles.
            ToastKind::Progress => 30000,
        }
    }

    /// A new toast replaces the one of the same type (one clipboard toast
    /// at a time); Copy and Cut share the clipboard type.
    fn same_type(self, other: ToastKind) -> bool {
        matches!(
            (self, other),
            (ToastKind::Info, ToastKind::Info)
                | (ToastKind::Success, ToastKind::Success)
                | (ToastKind::Error, ToastKind::Error)
                | (ToastKind::Clipboard { .. }, ToastKind::Clipboard { .. })
                | (ToastKind::Progress, ToastKind::Progress)
        )
    }

    /// The leading 16px glyph (`ToastOverlay.svelte`'s inline SVGs).
    pub fn glyph(self) -> &'static str {
        match self {
            ToastKind::Clipboard { cut: true } => "toast-cut",
            ToastKind::Clipboard { cut: false } => "toast-copy",
            ToastKind::Error => "toast-error",
            ToastKind::Info | ToastKind::Success | ToastKind::Progress => "toast-done",
        }
    }
}

/// A toast's trailing link (`ToastOptions.link`): its text, and the URL a
/// click opens in the browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastLink {
    pub url: String,
    pub label: String,
}

/// What a toast's action button does when clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastEffect {
    /// Turn "Show File Names in Tiles" back on (#2226).
    ShowTileNames,
}

/// A toast's action button (`Toast.action`): its text and what it does.
/// A click runs it and dismisses the toast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastAction {
    pub label: String,
    pub effect: ToastEffect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub id: u64,
    pub kind: ToastKind,
    pub message: String,
    pub link: Option<ToastLink>,
    pub action: Option<ToastAction>,
}

impl Toast {
    /// What the pill reads: a clipboard toast says how to paste.
    pub fn text(&self) -> String {
        match self.kind {
            ToastKind::Clipboard { .. } => format!("{} \u{2014} Ctrl+V to paste", self.message),
            _ => self.message.clone(),
        }
    }
}

/// The toasts on screen, oldest first (the overlay stacks them upward from
/// the bottom-right corner).
#[derive(Debug, Default)]
pub struct Toasts {
    items: Vec<Toast>,
    next: u64,
}

impl Toasts {
    /// Shows `message`, replacing a toast of the same type; returns its id
    /// for the timer that retires it.
    pub fn show(&mut self, kind: ToastKind, message: impl Into<String>) -> u64 {
        self.show_linked(kind, message, None)
    }

    /// [`Self::show`] with a trailing link.
    pub fn show_linked(
        &mut self,
        kind: ToastKind,
        message: impl Into<String>,
        link: Option<ToastLink>,
    ) -> u64 {
        self.show_with(kind, message, link, None)
    }

    /// [`Self::show_linked`] with an action button.
    pub fn show_with(
        &mut self,
        kind: ToastKind,
        message: impl Into<String>,
        link: Option<ToastLink>,
        action: Option<ToastAction>,
    ) -> u64 {
        let id = self.next;
        self.next += 1;
        self.items.retain(|t| !t.kind.same_type(kind));
        self.items.push(Toast {
            id,
            kind,
            // Names inside it may be wire text (`domain::wire`).
            message: crate::domain::wire::display(&message.into()),
            link,
            action,
        });
        id
    }

    /// Retires toast `id`; a replaced one is already gone.
    pub fn dismiss(&mut self, id: u64) -> bool {
        let before = self.items.len();
        self.items.retain(|t| t.id != id);
        self.items.len() != before
    }

    pub fn items(&self) -> &[Toast] {
        &self.items
    }
}

/// A toast's text and border colours (`.toast.clipboard`, `.cut`,
/// `.error`, `.success`): the variants differ by text colour, and errors
/// and successes tint their border.
pub fn colors(kind: ToastKind, t: &ThemeTokens) -> (Rgba, Rgba) {
    let stroke = t.surface_stroke;
    match kind {
        ToastKind::Clipboard { cut: false } => (t.accent, stroke),
        ToastKind::Clipboard { cut: true } => (t.caution, stroke),
        ToastKind::Error => (t.critical, Rgba(196, 43, 28, 51)),
        ToastKind::Success => (t.success, Rgba(15, 123, 15, 51)),
        ToastKind::Info | ToastKind::Progress => (t.text_primary, stroke),
    }
}

/// What the notice banner reports (`CrashKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashKind {
    Crash,
    UncleanExit,
}

/// `crashNoticeLead`: the banner's sentence before the file name.
pub fn crash_lead(kind: CrashKind) -> &'static str {
    match kind {
        CrashKind::UncleanExit => {
            "Tauri Explorer did not exit cleanly last time. Details were saved locally to"
        }
        CrashKind::Crash => "Tauri Explorer crashed last time. A report was saved locally to",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::theme::{DARK, LIGHT};

    #[test]
    fn a_toast_replaces_its_own_type_and_copy_and_cut_share_one() {
        let mut toasts = Toasts::default();
        let saved = toasts.show(ToastKind::Info, "Saved bad\u{EFFF}.png");
        assert_eq!(toasts.items[0].text(), "Saved bad\u{FFFD}.png");
        assert!(toasts.dismiss(saved));
        let copy = toasts.show(ToastKind::Clipboard { cut: false }, "Copied: a");
        toasts.show(ToastKind::Error, "nope");
        let cut = toasts.show(ToastKind::Clipboard { cut: true }, "Cut: a");
        let kinds: Vec<_> = toasts.items().iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            [ToastKind::Error, ToastKind::Clipboard { cut: true }],
            "the Cut replaced the Copy and stacks above the error"
        );
        assert!(!toasts.dismiss(copy), "already replaced");
        assert!(toasts.dismiss(cut));
        assert_eq!(toasts.items().len(), 1);
    }

    #[test]
    fn clipboard_toasts_say_how_to_paste_and_durations_match() {
        let t = Toast {
            id: 0,
            kind: ToastKind::Clipboard { cut: false },
            message: "Copied: notes.txt".into(),
            link: None,
            action: None,
        };
        assert_eq!(t.text(), "Copied: notes.txt \u{2014} Ctrl+V to paste");
        let e = Toast {
            kind: ToastKind::Error,
            ..t
        };
        assert_eq!(e.text(), "Copied: notes.txt");
        assert_eq!(ToastKind::Success.duration_ms(), 1500);
        assert_eq!(ToastKind::Error.duration_ms(), 3000);
    }

    #[test]
    fn variant_colours_resolve_in_both_themes() {
        for t in [LIGHT, DARK] {
            assert_eq!(colors(ToastKind::Clipboard { cut: false }, &t).0, t.accent);
            assert_eq!(colors(ToastKind::Clipboard { cut: true }, &t).0, t.caution);
            assert_eq!(
                colors(ToastKind::Error, &t),
                (t.critical, Rgba(196, 43, 28, 51))
            );
            assert_eq!(colors(ToastKind::Success, &t).0, t.success);
            assert_eq!(
                colors(ToastKind::Info, &t),
                (t.text_primary, t.surface_stroke)
            );
        }
    }

    #[test]
    fn the_banner_lead_names_the_kind() {
        assert!(crash_lead(CrashKind::UncleanExit).contains("did not exit cleanly"));
        assert!(crash_lead(CrashKind::Crash).contains("crashed last time"));
    }
}

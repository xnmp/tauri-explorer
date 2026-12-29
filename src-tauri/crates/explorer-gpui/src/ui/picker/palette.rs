//! What the palettes share (#2567): the command palette and Quick Open
//! (`ui::picker`), the theme and option pickers and Search in Files. The
//! highlighted row is tinted, not filled, so its text, icons and keys keep
//! their colours; what the query matched is in the accent.

use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::domain::theme::Rgba;
use crate::ui::icons;
use crate::ui::theme::{hsla, Tokens};

/// The card's, the list's and the rows' corners are concentric:
/// [`CARD_RADIUS`] is [`LIST_PADDING`] and [`ROW_RADIUS`].
pub const CARD_RADIUS: f32 = 14.;
pub const LIST_PADDING: f32 = 6.;
pub const ROW_RADIUS: f32 = 8.;
/// A command, file or option row.
pub const ROW: f32 = 38.;
/// How much of the accent tints the highlighted row, in percent.
pub const TINT: f32 = 16.;

/// What the card is filled with, under its rows.
pub fn ground(tk: &Tokens) -> Rgba {
    tk.bevel.as_ref().map_or(tk.t.background, |b| b.well)
}

/// The highlighted row's fill.
pub fn row_tint(tk: &Tokens) -> Rgba {
    tk.t.accent.mix_transparent(TINT).over(ground(tk))
}

/// A row's rounded box: tinted while highlighted, else lit under the pointer.
pub fn row_box<E: Styled + InteractiveElement + FluentBuilder>(
    row: E,
    selected: bool,
    tk: &Tokens,
) -> E {
    let hover = hsla(tk.t.hover.over(ground(tk)));
    row.rounded(tk.radius(ROW_RADIUS))
        .text_color(tk.c(|t| t.text_primary))
        .map(|d| {
            if selected {
                d.bg(hsla(row_tint(tk)))
            } else {
                d.hover(move |s| s.bg(hover))
            }
        })
}

/// `text` with the `marked` parts in the accent and semibold.
pub fn marked_text(
    text: String,
    marked: Vec<std::ops::Range<usize>>,
    tk: &Tokens,
) -> impl IntoElement {
    let style = HighlightStyle {
        color: Some(tk.c(|t| t.status_text.accent)),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };
    StyledText::new(text.clone())
        .with_highlights(marked.into_iter().map(|range| (range, style)))
        .test_text(text)
}

/// The mark of the choice in use.
pub fn check_mark(id: impl Into<ElementId>, tk: &Tokens) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .flex_none()
        .child(icons::artwork_image(
            icons::glyph("check", tk.t.accent),
            f32::from(tk.px(16.)),
        ))
        .into_any_element()
}

/// A heading over a group of rows, as tall as it is told.
pub fn section(label: &'static str, tk: &Tokens) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .px(tk.px(10.))
        .text_size(tk.text_px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(tk.c(|t| t.text_tertiary))
        .child(label.test_text(label))
}

/// A shortcut, one cap for each press: `Ctrl+K` `Ctrl+T`. The whole shortcut
/// is the group's text.
pub fn key_caps(shown: &str, tk: &Tokens) -> AnyElement {
    let cap = |(i, press): (usize, &str)| {
        div()
            .id(("key-cap", i))
            .test_support()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .min_w(tk.px(20.))
            .h(tk.px(20.))
            .px(tk.px(6.))
            .rounded(tk.radius(4.))
            .border_1()
            .border_color(hsla(tk.t.control_stroke.over(ground(tk))))
            .bg(hsla(tk.t.hover.over(ground(tk))))
            .text_size(tk.text_px(11.))
            .text_color(tk.c(|t| t.text_secondary))
            .child(with_arrows(press))
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(tk.px(4.))
        .children(shown.split(' ').enumerate().map(cap))
        .test_text(shown.to_string())
        .into_any_element()
}

/// Arrow keys as arrows, as the WebView prints them.
fn with_arrows(press: &str) -> String {
    let arrow = |key: &str| match key {
        "Up" => "\u{2191}".to_string(),
        "Down" => "\u{2193}".to_string(),
        "Left" => "\u{2190}".to_string(),
        "Right" => "\u{2192}".to_string(),
        key => key.to_string(),
    };
    press.split('+').map(arrow).collect::<Vec<_>>().join("+")
}

#[cfg(test)]
mod tests {
    use super::with_arrows;
    use crate::domain::theme::ThemeCatalog;

    #[test]
    fn arrow_keys_are_arrows_in_their_press() {
        assert_eq!(with_arrows("Ctrl+Left"), "Ctrl+\u{2190}");
        assert_eq!(with_arrows("Ctrl+Shift+E"), "Ctrl+Shift+E");
        assert_eq!(with_arrows("Ctrl++"), "Ctrl++");
    }

    /// The tint leaves names and matches readable in every theme.
    #[test]
    fn text_reads_on_the_tinted_row_in_every_theme() {
        let catalog = ThemeCatalog::new(&[]);
        for def in catalog.themes() {
            for premium in [false, true] {
                let t = catalog.tokens_for(&def.id, def.dark, premium);
                let row = t.accent.mix_transparent(super::TINT).over(t.background);
                for (what, ink, least) in [
                    ("a name", t.text_primary, 4.5),
                    ("a match", t.status_text.accent, 3.0),
                    ("a path", t.text_tertiary, 3.0),
                ] {
                    let ratio = ink.over(row).contrast(row);
                    assert!(
                        ratio >= least,
                        "{} (premium={premium}): {what} on the highlighted row: {ratio:.2}",
                        def.id
                    );
                }
            }
        }
    }
}

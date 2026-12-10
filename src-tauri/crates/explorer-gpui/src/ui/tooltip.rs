//! Hover tooltips (backlog `KIT-9`). The WebView has no tooltip of its own:
//! it sets `title=` and WebKitGTK shows a GTK 3 tooltip, which the page
//! cannot style. GPUI cannot show a GTK tooltip, so this draws the one the
//! WebView shows on Linux, from GTK 3.24's built-in Adwaita theme (read
//! from the CSS and the `GtkTooltipWindow` template inside
//! `libgtk-3.so.0` 3.24.32, the toolkit WebKit2GTK 4.1 uses):
//!
//! - `tooltip.background { background-color: rgba(0, 0, 0, 0.8); border:
//!   1px solid rgba(255, 255, 255, 0.1) }`, `tooltip { border-radius: 5px }`
//!   (dark and light Adwaita alike);
//! - `tooltip * { padding: 4px; color: white }` on the window's box and
//!   label, inside the template's 6px box margins: 14px from the border to
//!   the text on every side;
//! - the label wraps at `max-width-chars` 70, in the GTK font (11pt, about
//!   14.7px, on the default and the measured setup);
//! - GTK's hover timeout, 500ms (`gtk-tooltip-timeout`'s default), which is
//!   GPUI's own tooltip delay; a press or the pointer leaving hides it
//!   (GPUI's tooltip machinery, as GTK).
//!
//! Not drawn: `text-shadow: 0 1px black` (GPUI has no text shadow), GTK's
//! placement centred under the cursor (GPUI anchors the tooltip's corner at
//! the pointer; [`Look::below`] moves it under a 24px cursor as GTK does),
//! and the GTK font family (the shell's UI face instead). The tooltip is
//! the toolkit's, so the app's zoom does not scale it. The kit's tooltip
//! (a popover bubble with a ring and shadow) appears nowhere.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::*;

use crate::domain::theme::Rgba;
use crate::ui::theme::hsla;

/// A GTK tooltip's measured look (logical px, unscaled by the app zoom).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub fill: Rgba,
    pub stroke: Rgba,
    pub text: Rgba,
    pub radius: f32,
    /// Border to text, every side: the 6px box margin, the box's and the
    /// label's 4px padding.
    pub padding: f32,
    /// 11pt.
    pub font: f32,
    /// `max-width-chars: 70` at Pango's approximate character width
    /// (about half an em).
    pub max_width: f32,
    /// How far under the pointer the tooltip's top sits: GTK anchors it
    /// below the cursor's box (half a 24px cursor) plus its 4px gap; GPUI
    /// adds 1px of its own.
    pub below: f32,
}

pub const LOOK: Look = Look {
    fill: Rgba(0, 0, 0, 204),
    stroke: Rgba(255, 255, 255, 26),
    text: Rgba(255, 255, 255, 255),
    radius: 5.,
    padding: 14.,
    font: 11. * 96. / 72.,
    max_width: 70. * (11. * 96. / 72.) * 0.5,
    below: 15.,
};

/// A hover tooltip's text; [`Tooltip::build`] makes the view GPUI's
/// `.tooltip(..)` shows.
pub struct Tooltip {
    text: SharedString,
}

impl Tooltip {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Tooltip { text: text.into() }
    }

    pub fn build(self, _: &mut Window, cx: &mut App) -> AnyView {
        cx.new(|_| self).into()
    }
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let l = LOOK;
        let text = self.text.clone();
        div().pt(px(l.below)).child(
            div()
                .id("tooltip")
                .test_support()
                .max_w(px(l.max_width))
                .p(px(l.padding))
                .rounded(px(l.radius))
                .bg(hsla(l.fill))
                .border_1()
                .border_color(hsla(l.stroke))
                .font_family(crate::ui::theme::UI_FONT)
                .text_size(px(l.font))
                .line_height(relative(crate::ui::field::NORMAL_LINE))
                .font_weight(FontWeight::NORMAL)
                .text_color(hsla(l.text))
                .child(text.clone().test_text(text)),
        )
    }
}

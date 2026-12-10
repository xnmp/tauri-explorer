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
//!
//! GTK's showing rules, which GPUI's machinery lacks (KIT-B-R11): a press
//! hides the tooltip and none shows again until the pointer leaves the
//! widget and comes back, and none shows while a popup menu is up. GPUI
//! hides a shown tooltip on a press but lets one still waiting for its
//! delay appear, and shows it again on the next move. [`Tooltip::build`]
//! is where every tooltip in the shell is made, after the delay, so the
//! rules are kept there ([`Gate`]): a held tooltip is built empty, and
//! GPUI keeps that empty one "shown" while the pointer stays on the
//! target, so nothing shows until it leaves.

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

    /// The view GPUI shows once the hover delay has passed: this tooltip,
    /// or an empty one while GTK's rules hold it back ([`Gate::admit`]).
    pub fn build(self, window: &mut Window, cx: &mut App) -> AnyView {
        let shown = Built {
            window: window.window_handle(),
            text: self.text.clone(),
            at: cx.background_executor().now(),
            pointer: window.mouse_position(),
        };
        if Gate::admit(&shown, cx) {
            cx.new(|cx| {
                cx.on_release(move |_, cx| Gate::released(&shown, false, cx))
                    .detach();
                self
            })
            .into()
        } else {
            cx.new(|cx| {
                cx.on_release(move |_, cx| Gate::released(&shown, true, cx))
                    .detach();
                Held
            })
            .into()
        }
    }
}

/// A tooltip as GPUI built it: its window, text, and when and where the
/// pointer was.
struct Built {
    window: AnyWindowHandle,
    text: SharedString,
    at: std::time::Instant,
    pointer: Point<Pixels>,
}

impl Built {
    fn client(&self) -> u64 {
        self.window.window_id().as_u64()
    }
}

/// A tooltip GTK would not show: nothing drawn.
struct Held;

impl Render for Held {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// GPUI's tooltip delay (`DEFAULT_TOOLTIP_SHOW_DELAY`), which is GTK's
/// `gtk-tooltip-timeout` default: a tooltip is built this long after its
/// hover began, so a press within it came while it waited.
const DELAY: std::time::Duration = std::time::Duration::from_millis(500);

/// One window's tooltip rules state.
#[derive(Debug, Default, Clone)]
struct WindowGate {
    /// The last pointer press in the window.
    pressed: Option<std::time::Instant>,
    /// The tooltip on screen, by its text.
    shown: Option<SharedString>,
    /// The target pressed while its tooltip showed or waited: held back
    /// until the pointer leaves it.
    held: Option<SharedString>,
}

/// GTK's tooltip rules per window (by window id; [`forget`] drops a closed
/// window's). Targets are told apart by their tooltip's text, the one
/// identity a tooltip has here.
#[derive(Default)]
struct Gate(std::collections::HashMap<u64, WindowGate>);

impl Global for Gate {}

impl Gate {
    fn with<R>(client: u64, cx: &mut App, f: impl FnOnce(&mut WindowGate) -> R) -> R {
        f(cx.default_global::<Gate>().0.entry(client).or_default())
    }

    /// Whether the tooltip `t`, due now, shows.
    fn admit(t: &Built, cx: &mut App) -> bool {
        // A popup menu takes the pointer: no tooltip while one is up.
        let menu = MENUS.with(|m| m.get()) > 0;
        let (text, now) = (&t.text, t.at);
        Self::with(t.client(), cx, |g| {
            if g.held.as_ref().is_some_and(|h| h != text) {
                // The pointer is on another target: it left the held one.
                g.held = None;
            }
            if g.held.is_some() {
                return false;
            }
            // Pressed while it waited: hidden as GTK hides it on a press,
            // and held until the pointer leaves (a menu that press opened
            // closes with the pointer still there).
            if g.pressed.is_some_and(|at| at + DELAY >= now) {
                g.held = Some(text.clone());
                return false;
            }
            if menu {
                return false;
            }
            g.shown = Some(text.clone());
            true
        })
    }

    /// The tooltip `t` went away. GPUI takes one down when the pointer
    /// leaves its target, on a press ([`pointer_pressed`] holds that
    /// target) and on a key: only the first lets a held one show again,
    /// and a pointer that left has moved.
    fn released(t: &Built, held: bool, cx: &mut App) {
        if cx.try_global::<Gate>().is_none() {
            return;
        }
        let moved = t
            .window
            .update(cx, |_, window, _| {
                !window.last_input_was_keyboard() && window.mouse_position() != t.pointer
            })
            .unwrap_or(false);
        Self::with(t.client(), cx, |g| {
            if !held && g.shown.as_ref() == Some(&t.text) {
                g.shown = None;
            }
            let pressed_since = g.pressed.is_some_and(|at| at >= t.at);
            if held && moved && !pressed_since && g.held.as_ref() == Some(&t.text) {
                g.held = None;
            }
        })
    }
}

/// A pointer press anywhere in `window` (any button, as GTK): the tooltip on
/// screen is held until the pointer leaves its target, and one still
/// waiting will not show. Called from the window's one press listener
/// (`ui::workspace`).
pub fn pointer_pressed(window: &Window, cx: &mut App) {
    let client = window.window_handle().window_id().as_u64();
    let now = cx.background_executor().now();
    Gate::with(client, cx, |g| {
        g.pressed = Some(now);
        if let Some(text) = g.shown.take() {
            g.held = Some(text);
        }
    });
}

/// The window closed: its state goes.
pub fn forget(client: u64, cx: &mut App) {
    if let Some(gate) = cx.try_global::<Gate>() {
        if gate.0.contains_key(&client) {
            cx.global_mut::<Gate>().0.remove(&client);
        }
    }
}

thread_local! {
    /// Popup menus open on this (the UI) thread.
    static MENUS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Held by an open popup menu (the file menu and its kin, the tab menu,
/// the history menu): no tooltip shows while one is up, as GTK shows none
/// while a menu has the pointer grab (the WebView's menus also lay a
/// window-wide backdrop over every `title`).
#[derive(Debug)]
pub struct MenuGuard(());

impl MenuGuard {
    pub fn new() -> Self {
        MENUS.with(|m| m.set(m.get() + 1));
        MenuGuard(())
    }
}

impl Default for MenuGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for MenuGuard {
    fn drop(&mut self) {
        MENUS.with(|m| m.set(m.get().saturating_sub(1)));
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

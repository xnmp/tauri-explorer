//! Applies [`ThemeTokens`] to GPUI: the component library's theme (inputs,
//! menus, dialogs, notifications) and a [`Tokens`] global the shell's own
//! views read directly.

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{px, rgba, App, Global, Hsla, Pixels, Window, WindowAppearance};

use crate::domain::settings::Settings;
use crate::domain::theme::{theme_is_dark, tokens, Rgba, ThemeTokens};

pub fn hsla(c: Rgba) -> Hsla {
    rgba(u32::from_be_bytes([c.0, c.1, c.2, c.3])).into()
}

/// Active tokens plus zoom, readable from any render.
#[derive(Clone, Copy)]
pub struct Tokens {
    pub t: ThemeTokens,
    /// Zoom level / 100.
    pub scale: f32,
}

impl Global for Tokens {}

impl Tokens {
    pub fn get(cx: &App) -> Tokens {
        *cx.global::<Tokens>()
    }

    /// A design-pixel length scaled by zoom.
    pub fn px(&self, v: f32) -> Pixels {
        px((v * self.scale).round())
    }

    pub fn c(&self, f: impl Fn(&ThemeTokens) -> Rgba) -> Hsla {
        hsla(f(&self.t))
    }
}

/// Whether `settings` draw dark in `window` (`system` follows the window's
/// appearance).
pub fn is_dark(settings: &Settings, window: &Window) -> bool {
    let system_dark = matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    theme_is_dark(&settings.theme, system_dark)
}

/// Applies the theme and zoom of `settings` (no-op when already applied).
pub fn apply_settings(settings: &Settings, window: &Window, cx: &mut App) {
    let dark = is_dark(settings, window);
    let scale = settings.zoom_level as f32 / 100.0;
    if cx
        .try_global::<Tokens>()
        .is_some_and(|t| t.t.dark == dark && t.scale == scale)
    {
        return;
    }
    apply(dark, settings.zoom_level, cx);
}

pub fn apply(dark: bool, zoom: u32, cx: &mut App) {
    let t = tokens(dark);
    cx.set_global(Tokens {
        t,
        scale: zoom as f32 / 100.0,
    });
    Theme::change(
        if t.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    // Overrides must follow `change`, which reloads the registered theme.
    Theme::update(cx, |theme| {
        let c = |v: Rgba| hsla(v);
        theme.colors.background = c(t.background);
        theme.colors.foreground = c(t.text_primary);
        theme.colors.muted_foreground = c(t.text_secondary);
        theme.colors.primary = c(t.accent);
        theme.colors.primary_foreground = c(t.text_on_accent);
        theme.colors.ring = c(t.accent);
        theme.colors.selection = c(t.accent).opacity(0.25);
        theme.colors.border = c(t.divider.over(t.background));
        theme.colors.input = c(t.control_stroke.over(t.background)).opacity(1.0);
        theme.colors.list_hover = c(t.hover.over(t.background));
        theme.colors.list_active = c(t.selection().over(t.background));
        theme.colors.list_active_border = c(t.accent);
        theme.colors.popover = c(t.acrylic.over(t.background));
        theme.colors.popover_foreground = c(t.text_primary);
        theme.colors.danger = c(t.critical);
        theme.colors.sidebar = c(t.card_secondary.over(t.background));
        // Tables (the CSV preview) sit on the card surface.
        theme.colors.table = c(t.card.over(t.background));
        theme.colors.table_even = c(t.hover.over(t.card.over(t.background)));
        theme.colors.table_head = c(t.card_secondary.over(t.background));
        theme.colors.table_head_foreground = c(t.text_primary);
        theme.colors.table_hover = c(t.hover.over(t.background));
        theme.colors.table_row_border = c(t.divider.over(t.background));
        theme.font_size = px(14.0 * zoom as f32 / 100.0);
    });
}

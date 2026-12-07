//! Applies [`ThemeTokens`] to GPUI: the component library's theme (inputs,
//! menus, dialogs, notifications) and a [`Tokens`] global the shell's own
//! views read directly.

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{px, rgba, App, Global, Hsla, Pixels, SharedString, Window, WindowAppearance};

use crate::domain::settings::Settings;
use crate::domain::theme::{Rgba, ThemeTokens};
use crate::ui::app_state::AppState;

pub fn hsla(c: Rgba) -> Hsla {
    rgba(u32::from_be_bytes([c.0, c.1, c.2, c.3])).into()
}

/// The UI typeface (`--font-family`, `routes/+page.svelte`). The WebView
/// bundles Inter; this shell embeds its static Regular, Medium, SemiBold and
/// Bold faces (SIL OFL, `assets/fonts/LICENSE-Inter.txt`), so text looks the
/// same on every platform whether or not Inter is installed.
pub const UI_FONT: &str = "Inter";

const INTER_FACES: [&[u8]; 4] = [
    include_bytes!("../../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../../assets/fonts/Inter-Bold.ttf"),
];

/// Registers the embedded UI faces with the text system. A failure leaves
/// the platform's fallback font in place (text still renders).
pub fn load_fonts(cx: &mut App) {
    let faces = INTER_FACES
        .iter()
        .map(|b| std::borrow::Cow::Borrowed(*b))
        .collect();
    if let Err(e) = cx.text_system().add_fonts(faces) {
        eprintln!("explorer-gpui: could not load the Inter UI font: {e}");
    }
}

/// The dim layer under a centred dialog (`Modal.svelte`): black at 30%, 50%
/// in a dark scheme. (The WebView also blurs it 4px; GPUI has no backdrop
/// blur.)
pub fn modal_backdrop(dark: bool) -> Hsla {
    gpui_kit::black().opacity(if dark { 0.5 } else { 0.3 })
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

/// The theme drawn now: its id (a picker preview included), resolved from
/// the catalog (`AppState::themes`).
#[derive(Clone, Default)]
pub struct ActiveTheme {
    pub id: String,
}

impl Global for ActiveTheme {}

/// Whether the window's appearance is dark (the `system` theme).
pub fn system_dark(window: &Window) -> bool {
    matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// Whether `settings` draw dark in `window` (`system` follows the window's
/// appearance; any other theme by its colour scheme).
pub fn is_dark(settings: &Settings, window: &Window, cx: &App) -> bool {
    AppState::get(cx)
        .themes
        .resolve(&settings.theme, system_dark(window))
        .dark
}

/// Applies the theme and zoom of `settings` (no-op when already applied).
pub fn apply_settings(settings: &Settings, window: &Window, cx: &mut App) {
    apply_theme(&settings.theme, settings.zoom_level, window, cx);
}

/// Draws theme `id` without saving it (the theme picker's live preview).
pub fn preview(id: &str, window: &Window, cx: &mut App) {
    let zoom = AppState::get(cx).settings.zoom_level;
    apply_theme(id, zoom, window, cx);
}

fn apply_theme(requested: &str, zoom: u32, window: &Window, cx: &mut App) {
    let state = AppState::get(cx);
    let catalog = &state.themes;
    let def = catalog.resolve(requested, system_dark(window));
    // Premium Theme Effects pick the theme's variable set (#437).
    let premium = state.settings.premium_theme;
    let (id, t) = (def.id.clone(), catalog.tokens_for(&def.id, false, premium));
    let scale = zoom as f32 / 100.0;
    let same = cx
        .try_global::<Tokens>()
        .is_some_and(|tk| tk.t == t && tk.scale == scale)
        && cx.try_global::<ActiveTheme>().is_some_and(|a| a.id == id);
    if !same {
        apply(t, &id, zoom, cx);
    }
}

/// The installed monospace family. A bare `"monospace"` is not a family GPUI
/// resolves on Linux, so text asked for in it fell back to the UI font.
pub fn mono_font(cx: &App) -> SharedString {
    cx.global::<Theme>().mono_font_family.clone()
}

/// Draws tokens `t` (theme `id`) at `zoom`.
pub fn apply(t: ThemeTokens, id: &str, zoom: u32, cx: &mut App) {
    cx.set_global(ActiveTheme { id: id.to_string() });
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
        theme.font_family = UI_FONT.into();
        // gpui-component dialogs (delete, conflict) dim the window like
        // the shell's own modals.
        theme.overlay = modal_backdrop(t.dark);
        // The client-side window frame (`--radius-window`, the body's inset
        // `--surface-stroke` ring) and the title row's controls.
        theme.window_radius = px(10.);
        // `--radius-sm`: inputs, buttons and menus (menus take 16px in the
        // WebView; gpui-component rounds them with this radius).
        theme.radius = px(8.);
        theme.window_border = c(t.surface_stroke.over(t.background));
        theme.title_bar = c(t.tab_strip_shade());
        theme.title_bar_border = c(t.tab_strip_shade());
        theme.secondary_hover = c(t.control_fill_secondary.over(t.tab_strip_shade()));
        theme.secondary_foreground = c(t.text_primary);
        theme.danger_foreground = c(Rgba::hex(0xffffff));
        theme.font_size = px(14.0 * zoom as f32 / 100.0);
        // Toasts stack bottom-right, 16px in, as `ToastOverlay.svelte` does;
        // top-right would cover the pane toolbars (the Recycle Bin's Restore).
        theme.notification.placement = gpui_kit::Anchor::BottomRight;
    });
}

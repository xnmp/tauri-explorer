//! Applies [`ThemeTokens`] to GPUI: the component library's theme (inputs,
//! menus, dialogs, notifications) and a [`Tokens`] global the shell's own
//! views read directly.

use std::collections::HashMap;
use std::rc::{Rc, Weak};

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    px, rgba, App, Global, Hsla, Pixels, SharedString, Window, WindowAppearance, WindowId,
};

use crate::domain::file_icons::{pack_for, IconPack};
use crate::domain::settings::Settings;
use crate::domain::theme::{ui_font, Rgba, ThemeTokens, UiFont};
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

/// `--font-size-body` (`routes/+page.svelte`), the body's type size.
pub const BODY_FONT_SIZE: f32 = 14.;
/// `--letter-spacing-tight` (`routes/+page.svelte`), the body's tracking.
pub const BODY_TRACKING_EM: f32 = -0.01;
/// `--letter-spacing-wide` (`routes/+page.svelte`): section headers.
pub const WIDE_TRACKING_EM: f32 = 0.04;

/// A form control's tracking: WebKit's UA stylesheet gives `button`,
/// `input`, `textarea` and `select` `letter-spacing: normal`, so they and
/// everything inside them drop the body's tracking unless the app's CSS
/// sets one on them (`PS-2`). Text fields shape without spacing already
/// (gpui-base's input calls the unspaced `shape_line`).
pub const FORM_CONTROL_TRACKING: Pixels = Pixels::ZERO;

/// Active tokens plus zoom, readable from any render.
#[derive(Clone, Copy)]
pub struct Tokens {
    pub t: ThemeTokens,
    /// Zoom level / 100.
    pub scale: f32,
    /// The file icon pack drawn (`iconThemeStore.effectiveTheme`).
    pub icon_pack: IconPack,
}

impl Global for Tokens {}

/// The pack drawn with theme tokens `t`: the saved `iconTheme`, resolved
/// against the theme's suggestion.
fn icon_pack(t: &ThemeTokens, cx: &App) -> IconPack {
    let choice = cx
        .try_global::<AppState>()
        .map(|s| s.settings.icon_theme.clone())
        .unwrap_or_default();
    pack_for(&choice, t.icons.suggestion)
}

/// Switch Icon Theme...'s live previews, one per window
/// (`iconThemeStore.previewTheme` lives in each WebView window). The
/// picker holds each preview ([`preview_icon_pack`]); this keeps only a
/// weak reference, so a preview ends with its picker however that goes:
/// closed, replaced, or its window closed.
#[derive(Default)]
struct IconPreviews(HashMap<WindowId, Weak<IconPack>>);

impl Global for IconPreviews {}

/// Draws `pack` in `window` while the returned handle lives.
pub fn preview_icon_pack(pack: IconPack, window: &mut Window, cx: &mut App) -> Rc<IconPack> {
    let held = Rc::new(pack);
    let previews = &mut cx.default_global::<IconPreviews>().0;
    previews.retain(|_, p| p.strong_count() > 0);
    previews.insert(window.window_handle().window_id(), Rc::downgrade(&held));
    window.refresh();
    held
}

impl Tokens {
    pub fn get(cx: &App) -> Tokens {
        *cx.global::<Tokens>()
    }

    /// The tokens `window` draws with: [`Tokens::get`], in the icon pack
    /// its Switch Icon Theme... picker previews, if it shows one.
    pub fn in_window(window: &Window, cx: &App) -> Tokens {
        let mut tk = Tokens::get(cx);
        if let Some(pack) = cx
            .try_global::<IconPreviews>()
            .and_then(|p| p.0.get(&window.window_handle().window_id()))
            .and_then(Weak::upgrade)
        {
            tk.icon_pack = *pack;
        }
        tk
    }

    /// A design-pixel length scaled by zoom.
    pub fn px(&self, v: f32) -> Pixels {
        px((v * self.scale).round())
    }

    /// A type size scaled by zoom, unrounded (`FRAC-R1`): WebKit sets 13px
    /// text at 140% in 18.2px, where [`Self::px`] gives 18. Glyph advances
    /// scale with it; a line box sized from it (GPUI rounds a text line to
    /// whole pixels) needs WebKit's own rounding where a test pins it
    /// (`domain::dialog::webkit_normal_line`, `ui::frac_rows`).
    pub fn text_px(&self, v: f32) -> Pixels {
        px(v * self.scale)
    }

    /// CSS `letter-spacing: <em>em` declared on text of `font_size` design
    /// px, scaled by zoom (`PS-2`). CSS computes an `em` spacing where it is
    /// declared and children inherit the length, so the body's -0.01em is
    /// -0.14px in every run under it whatever its size.
    pub fn tracking(&self, em: f32, font_size: f32) -> Pixels {
        px(em * font_size * self.scale)
    }

    /// The body's tracking (`+page.svelte`: `body { font-size:
    /// var(--font-size-body); letter-spacing: var(--letter-spacing-tight) }`,
    /// 14px and -0.01em), which every element but a form control inherits.
    pub fn body_tracking(&self) -> Pixels {
        self.tracking(BODY_TRACKING_EM, BODY_FONT_SIZE)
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
    /// The family the UI draws in: the theme's `--font-family` walked as
    /// WebKit does (`hacker.css` is monospace), empty for [`UI_FONT`].
    pub font: SharedString,
}

impl Global for ActiveTheme {}

/// The family the UI text draws in: the active theme's `--font-family`
/// ([`ActiveTheme::font`]), else [`UI_FONT`].
pub fn ui_font_family(cx: &App) -> SharedString {
    cx.try_global::<ActiveTheme>()
        .map(|t| t.font.clone())
        .filter(|f| !f.is_empty())
        .unwrap_or_else(|| UI_FONT.into())
}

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
    apply_theme(&settings.theme, settings.zoom_level as f32, window, cx);
}

/// Draws theme `id` without saving it (the theme picker's live preview).
pub fn preview(id: &str, window: &Window, cx: &mut App) {
    let zoom = AppState::get(cx).settings.zoom_level as f32;
    apply_theme(id, zoom, window, cx);
}

fn apply_theme(requested: &str, zoom: f32, window: &Window, cx: &mut App) {
    let state = AppState::get(cx);
    let catalog = &state.themes;
    let def = catalog.resolve(requested, system_dark(window));
    // Premium Theme Effects pick the theme's variable set (#437).
    let premium = state.settings.premium_theme;
    let (id, t) = (def.id.clone(), catalog.tokens_for(&def.id, false, premium));
    let scale = zoom / 100.0;
    let same = cx
        .try_global::<Tokens>()
        .is_some_and(|tk| tk.t == t && tk.scale == scale && tk.icon_pack == icon_pack(&t, cx))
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

/// CSS's generic `monospace`, as the WebView resolves it (`TILES-R2`):
/// WebKitGTK asks fontconfig (`fc-match monospace`: Nimbus Mono PS on a
/// stock Arch, DejaVu Sans Mono on Ubuntu), macOS WebKit maps it to
/// Courier, WebView2 to Consolas. Resolved once per process; without
/// `fc-match` (no fontconfig tools installed) it is the theme's mono family
/// ([`mono_font`]). Only text the WebView sets in a bare `monospace` takes
/// it (the Quick Open and palette debug blocks).
pub fn css_monospace(cx: &App) -> SharedString {
    static FAMILY: std::sync::OnceLock<Option<SharedString>> = std::sync::OnceLock::new();
    FAMILY
        .get_or_init(|| {
            // A family the text system cannot load would fall back to the
            // UI face, not a monospace one: keep the theme's then.
            platform_monospace()
                .filter(|family| cx.text_system().all_font_names().contains(family))
                .map(SharedString::from)
        })
        .clone()
        .unwrap_or_else(|| mono_font(cx))
}

/// A monospace stack the WebView names before CSS's `monospace` (TEXT-O3).
#[derive(Clone, Copy)]
pub enum MonoStack {
    /// `PreviewTextDocument.svelte:35,184`: `.preview-text` and Markdown
    /// `code`.
    Preview,
    /// `PreviewDiffLines.svelte:62`, `ScmSection.svelte:382`: `ui-monospace,
    /// SFMono-Regular, Menlo, monospace`. `ui-monospace` names no family
    /// (WebKit maps it to SF Mono on macOS only), so it is skipped.
    System,
    /// `ContentSearchDialog.svelte:684`, `.match-row`.
    SearchMatch,
}

/// Standard (`liga`) and contextual (`calt`) ligatures off, so each
/// character of monospace text keeps its own cell: xterm.js draws no
/// ligatures by default, and the WebView's code preview drew `->` as two
/// characters in Cascadia Code (parity run 2026-12-14-125409, PIX-4(d)).
/// With them on, a font such as Nimbus Mono PS shapes `fi`/`ffi` to one
/// glyph and every later terminal column paints left of the cell the
/// pointer and the cursor use. One shared list, since the terminal builds a
/// run per span per frame.
pub fn no_ligatures() -> gpui_kit::FontFeatures {
    static OFF: std::sync::LazyLock<gpui_kit::FontFeatures> = std::sync::LazyLock::new(|| {
        gpui_kit::FontFeatures(std::sync::Arc::new(vec![
            ("liga".into(), 0),
            ("calt".into(), 0),
        ]))
    });
    OFF.clone()
}

/// CSS `font-variant-numeric: tabular-nums`: every figure one width.
pub fn tabular_nums() -> gpui_kit::FontFeatures {
    static TNUM: std::sync::LazyLock<gpui_kit::FontFeatures> = std::sync::LazyLock::new(|| {
        gpui_kit::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
    });
    TNUM.clone()
}

/// The first family of `stack` installed, else CSS's `monospace`
/// ([`css_monospace`]), as WebKit walks a `font-family` list. Resolved once
/// per process and stack.
pub fn mono_stack(stack: MonoStack, cx: &App) -> SharedString {
    static FAMILIES: [std::sync::OnceLock<Option<SharedString>>; 3] =
        [const { std::sync::OnceLock::new() }; 3];
    let families: &[&str] = match stack {
        MonoStack::Preview => &["Cascadia Code", "Fira Code", "Consolas"],
        MonoStack::System => &["SFMono-Regular", "Menlo"],
        MonoStack::SearchMatch => &["SF Mono", "Monaco", "Consolas"],
    };
    FAMILIES[stack as usize]
        .get_or_init(|| {
            let names = cx.text_system().all_font_names();
            families
                .iter()
                .find(|family| names.iter().any(|n| n == *family))
                .map(|family| SharedString::from(*family))
        })
        .clone()
        .unwrap_or_else(|| css_monospace(cx))
}

#[cfg(target_os = "linux")]
pub(crate) fn fc_match_family(pattern: &str) -> Option<String> {
    // Runtime detection: a system without fontconfig's tools keeps the
    // caller's fallback family.
    let out = std::process::Command::new("fc-match")
        .args(["-f", "%{family[0]}", "--", pattern])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| fc_family(&String::from_utf8_lossy(&out.stdout)))
        .flatten()
}

#[cfg(target_os = "linux")]
fn platform_monospace() -> Option<String> {
    fc_match_family("monospace")
}

#[cfg(target_os = "macos")]
fn platform_monospace() -> Option<String> {
    Some("Courier".into())
}

#[cfg(target_os = "windows")]
fn platform_monospace() -> Option<String> {
    Some("Consolas".into())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn platform_monospace() -> Option<String> {
    None
}

/// The family `fc-match -f '%{family[0]}'` printed: its first name,
/// trimmed (fontconfig escapes nothing here; a localized list never
/// reaches `family[0]`).
pub fn fc_family(output: &str) -> Option<String> {
    let name = output.lines().next()?.split(',').next()?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Draws tokens `t` (theme `id`) at `zoom`.
pub fn apply(t: ThemeTokens, id: &str, zoom: f32, cx: &mut App) {
    let state = AppState::get(cx);
    let font = state
        .themes
        .lookup_for(
            state.themes.resolve(id, false),
            "font-family",
            state.settings.premium_theme,
        )
        .map_or(UiFont::Default, |v| {
            let names = cx.text_system().all_font_names();
            ui_font(Some(&v), |f| names.iter().any(|n| n == f))
        });
    let font: SharedString = match font {
        UiFont::Default => UI_FONT.into(),
        UiFont::Named(name) => name.into(),
        UiFont::Monospace => css_monospace(cx),
    };
    cx.set_global(ActiveTheme {
        id: id.to_string(),
        font: font.clone(),
    });
    cx.set_global(Tokens {
        t,
        scale: zoom / 100.0,
        icon_pack: icon_pack(&t, cx),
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
        // `.preview-markdown a`: `var(--accent-text, var(--accent))`.
        theme.colors.link = c(t.status_text.accent);
        theme.colors.link_hover = c(t.status_text.accent);
        // `::selection { background: color-mix(in srgb, var(--accent) 30%,
        // transparent) }` (`+page.svelte`, PX5-N4).
        theme.colors.selection = c(t.accent).opacity(0.3);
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
        theme.font_family = font;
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
        theme.font_size = px(14.0 * zoom / 100.0);
        // Toasts stack bottom-right, 16px in, as `ToastOverlay.svelte` does;
        // top-right would cover the pane toolbars (the Recycle Bin's Restore).
        theme.notification.placement = gpui_kit::Anchor::BottomRight;
    });
}

#[cfg(test)]
mod tests {
    use super::fc_family;

    /// WebKit lays a line out at its font's ascent and descent each rounded
    /// to a device pixel; painted unrounded, the baseline of 13px type at
    /// 140% sat 0.4px above the WebView's (sidebar rows, breadcrumb: Run 7).
    #[test]
    fn glyphs_are_placed_on_webkits_whole_pixel_ascent_and_descent() {
        let (ascent, descent) =
            gpui_kit::whole_pixel_metrics(gpui_kit::px(17.63 / 1.4), gpui_kit::px(4.39 / 1.4), 1.4);
        assert!((f32::from(ascent) * 1.4 - 18.0).abs() < 1e-3);
        assert!((f32::from(descent) * 1.4 - 4.0).abs() < 1e-3);
        // At 100% a whole-pixel font is unchanged.
        let (ascent, _) = gpui_kit::whole_pixel_metrics(gpui_kit::px(12.0), gpui_kit::px(4.0), 1.0);
        assert_eq!(f32::from(ascent), 12.0);
    }

    #[test]
    fn fc_match_output_gives_its_first_family() {
        assert_eq!(
            fc_family("Nimbus Mono PS").as_deref(),
            Some("Nimbus Mono PS")
        );
        assert_eq!(
            fc_family("DejaVu Sans Mono\n").as_deref(),
            Some("DejaVu Sans Mono")
        );
        assert_eq!(
            fc_family("Noto Sans Mono,Noto Sans Mono Regular").as_deref(),
            Some("Noto Sans Mono")
        );
        assert_eq!(fc_family("  \n"), None);
        assert_eq!(fc_family(""), None);
    }
}

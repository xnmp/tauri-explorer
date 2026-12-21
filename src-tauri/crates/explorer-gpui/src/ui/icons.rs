//! Entry icons in the active icon pack (`domain::file_icons::EntryArt`:
//! Material, Classic, Minimal or Catppuccin, chosen by `Tokens::icon_pack`),
//! rasterised at the exact device size they are drawn at. GPUI's `svg()` paints a single-colour mask, so the artwork
//! goes through the SVG renderer into images instead, cached per artwork,
//! colour and device size, which keeps icons crisp at every zoom and scale.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::{
    div, img, px, size, white, AnyElement, App, DevicePixels, FontWeight, Global, ImageCacheError,
    ImageSource, InteractiveElement as _, IntoElement, ParentElement as _, RenderImage,
    SharedString, Styled as _, SvgSize, Window,
};

use crate::domain::file_icons::{self, EntryArt, FolderDecoration, IconPack};
use crate::domain::theme::Rgba;
use crate::ui::app_state::AppState;
use crate::ui::theme::Tokens;

/// Rasterised icons by (artwork key, device pixels).
#[derive(Default)]
struct IconCache(HashMap<(String, u32), Option<Arc<RenderImage>>>);

impl Global for IconCache {}

/// The artwork an entry draws, with everything that changes its pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Artwork {
    /// An entry's file or folder icon in a pack.
    Entry(EntryArt),
    /// A single-colour WebView glyph ([`glyph_svg`]) painted in `color`
    /// (`#rrggbb`); its own opacities are kept.
    Glyph { name: &'static str, color: String },
    /// Another artwork as a one-colour silhouette (`filter: brightness(0)
    /// invert(1)` makes a Quick Open icon white on its accent row).
    Mono { inner: Box<Artwork>, color: String },
    /// Ready-made SVG markup (colours resolved), cached under `key`, which
    /// must name everything that changes its pixels (the folder preview's
    /// layers).
    Markup { key: String, svg: String },
    /// A plugin's file icon: its own self-contained SVG (`registerFileIcon`).
    Plugin(String),
}

impl Artwork {
    /// What an entry draws in the window's icon pack (`FileIcon.svelte`).
    /// `size` above 24px is the large (Tiles) art.
    pub fn for_entry(
        tokens: &Tokens,
        name: &str,
        is_dir: bool,
        is_git_repo: bool,
        is_symlink: bool,
        size: f32,
        cx: &App,
    ) -> Self {
        // A plugin's artwork for the extension wins over every pack (#1523).
        let plugin = cx
            .try_global::<AppState>()
            .and_then(|state| state.plugins.registry.file_icon(name, is_dir));
        if let Some(icon) = plugin {
            return Artwork::Plugin(icon.svg.clone());
        }
        Artwork::Entry(EntryArt::of(
            tokens.icon_pack,
            &tokens.t,
            name,
            is_dir,
            FolderDecoration::of(is_symlink, is_git_repo),
            size > 24.0,
        ))
    }

    pub(crate) fn key(&self) -> String {
        match self {
            Artwork::Entry(art) => format!("entry:{art:?}"),
            Artwork::Glyph { name, color } => format!("glyph:{name}:{color}"),
            Artwork::Mono { inner, color } => format!("mono:{color}:{}", inner.key()),
            Artwork::Markup { key, .. } => format!("markup:{key}"),
            Artwork::Plugin(svg) => {
                use std::hash::{Hash as _, Hasher as _};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                svg.hash(&mut h);
                format!("plugin:{:x}:{}", h.finish(), svg.len())
            }
        }
    }

    pub(crate) fn svg(&self) -> Option<String> {
        match self {
            Artwork::Entry(art) => art.svg(),
            Artwork::Glyph { name, color } => {
                glyph_svg(name).map(|svg| svg.replace("currentColor", color))
            }
            Artwork::Mono { inner, color } => inner.svg().map(|svg| silhouette(&svg, color)),
            Artwork::Markup { svg, .. } | Artwork::Plugin(svg) => Some(svg.clone()),
        }
    }
}

/// Every colour in `svg` (`#rgb` / `#rrggbb` and `white` / `black`) replaced
/// by `color`; `none` and opacities are kept, so shapes keep their outline.
pub fn silhouette(svg: &str, color: &str) -> String {
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(i) = rest.find('#') {
        out.push_str(&rest[..i]);
        let hex = rest[i + 1..]
            .chars()
            .take_while(char::is_ascii_hexdigit)
            .count();
        if hex == 3 || hex == 6 {
            out.push_str(color);
            rest = &rest[i + 1 + hex..];
        } else {
            out.push('#');
            rest = &rest[i + 1..];
        }
    }
    out.push_str(rest);
    out.replace("\"white\"", &format!("\"{color}\""))
        .replace("\"black\"", &format!("\"{color}\""))
}

/// An entry's icon as a one-colour silhouette in `color`.
pub fn entry_silhouette(
    tokens: &Tokens,
    name: &str,
    is_dir: bool,
    color: Rgba,
    size: f32,
    cx: &App,
) -> impl IntoElement {
    let logical = (size * tokens.scale).round();
    let inner = Artwork::for_entry(tokens, name, is_dir, false, false, size, cx);
    artwork_image(
        Artwork::Mono {
            inner: Box::new(inner),
            color: rgb_hex(color),
        },
        logical,
    )
}

/// A glyph in `color`.
pub fn glyph(name: &'static str, color: Rgba) -> Artwork {
    Artwork::Glyph {
        name,
        color: rgb_hex(color),
    }
}

/// Single-colour glyphs copied from the WebView's inline SVGs (16-unit
/// boxes unless noted): sidebar rows (`FilesSidebarView.svelte`) and the
/// title bar's window controls (`TitleBar.svelte`, 10-unit boxes). Section
/// chevrons turn, so they are `svg()`s (`ui::motion::chevron`).
pub fn glyph_svg(name: &str) -> Option<&'static str> {
    Some(match name {
        // `DeleteDialog.svelte`'s `.dialog-icon` (32-unit box).
        "dialog-critical" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32" fill="none"><circle cx="16" cy="16" r="14" stroke="currentColor" stroke-width="2"/><path d="M16 9V18M16 23V21" stroke="currentColor" stroke-width="2.5" stroke-linecap="round"/></svg>"#
        }
        // `ConflictDialog.svelte`'s header (24-unit box, the caution
        // colour as stroke and 15% fill).
        "dialog-caution" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none"><path d="M12 2L22 20H2L12 2Z" stroke="currentColor" stroke-width="1.5" fill="currentColor" fill-opacity="0.15"/><path d="M12 10V14M12 17V16" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>"#
        }
        "download" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M8 2V10M8 10L5 7M8 10L11 7M3 12H13" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        "document" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M4 2C4 1.44772 4.44772 1 5 1H11L15 5V14C15 14.5523 14.5523 15 14 15H5C4.44772 15 4 14.5523 4 14V2Z" stroke="currentColor" stroke-width="1.25"/><path d="M11 1V4C11 4.55228 11.4477 5 12 5H15" stroke="currentColor" stroke-width="1.25"/><path d="M6.5 7.5H12.5M6.5 10H12.5M6.5 12.5H10" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/></svg>"#
        }
        "picture" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><rect x="2" y="3" width="12" height="10" rx="1" stroke="currentColor" stroke-width="1.25"/><circle cx="5.5" cy="6.5" r="1" fill="currentColor"/><path d="M2 10L5 7L8 10L11 7L14 10V12C14 12.5523 13.5523 13 13 13H3C2.44772 13 2 12.5523 2 12V10Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/></svg>"#
        }
        "video" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><rect x="2" y="4" width="9" height="8" rx="1" stroke="currentColor" stroke-width="1.25"/><path d="M11 7L14 5V11L11 9" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/></svg>"#
        }
        "music" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M6 11.5C6 12.3284 5.32843 13 4.5 13C3.67157 13 3 12.3284 3 11.5C3 10.6716 3.67157 10 4.5 10C5.32843 10 6 10.6716 6 11.5ZM6 11.5V3L13 2V9.5M13 9.5C13 10.3284 12.3284 11 11.5 11C10.6716 11 10 10.3284 10 9.5C10 8.67157 10.6716 8 11.5 8C12.3284 8 13 8.67157 13 9.5Z" stroke="currentColor" stroke-width="1.25"/></svg>"#
        }
        "recycle-bin" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M3.5 4.5H12.5L11.7 14H4.3L3.5 4.5ZM6 2H10L10.75 3.5H5.25L6 2ZM2.5 3.5H13.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/><path d="M6.5 7V11.5M9.5 7V11.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/></svg>"#
        }
        "drive" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><rect x="2" y="4" width="12" height="8" rx="1.5" stroke="currentColor" stroke-width="1.25"/><circle cx="11" cy="8" r="0.9" fill="currentColor"/><path d="M4 4V3M6 4V3" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/></svg>"#
        }
        // The WebView's Cloud & Remote glyph (`FilesSidebarView.svelte`).
        // The Google "G" (`FilesSidebarView.svelte`), its own colours.
        "google-drive" => {
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 48 48"><path fill="#4285F4" d="M45.12 24.5c0-1.56-.14-3.06-.4-4.5H24v8.51h11.84c-.51 2.75-2.06 5.08-4.39 6.64v5.52h7.11c4.16-3.83 6.56-9.47 6.56-16.17z"/><path fill="#34A853" d="M24 46c5.94 0 10.92-1.97 14.56-5.33l-7.11-5.52c-1.97 1.32-4.49 2.1-7.45 2.1-5.73 0-10.58-3.87-12.31-9.07H4.34v5.7C7.96 41.07 15.4 46 24 46z"/><path fill="#FBBC05" d="M11.69 28.18c-.44-1.32-.69-2.73-.69-4.18s.25-2.86.69-4.18v-5.7H4.34A21.99 21.99 0 0 0 2 24c0 3.55.85 6.91 2.34 9.88l7.35-5.7z"/><path fill="#EA4335" d="M24 10.75c3.23 0 6.13 1.11 8.41 3.29l6.31-6.31C34.91 4.18 29.93 2 24 2 15.4 2 7.96 6.93 4.34 14.12l7.35 5.7c1.73-5.2 6.58-9.07 12.31-9.07z"/></svg>"##
        }
        // Tux for a WSL distribution (`static/tux.svg`).
        "tux" => include_str!("../../../../../static/tux.svg"),
        "cloud" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M4 11a3 3 0 0 1 0-6 4 4 0 0 1 7.6-1.2A3 3 0 0 1 12 11H4z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/></svg>"#
        }
        "bookmark-folder" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M2 5.5C2 4.67157 2.67157 4 3.5 4H6.17157C6.43679 4 6.69114 4.10536 6.87868 4.29289L8.12132 5.53553C8.30886 5.72307 8.56321 5.82843 8.82843 5.82843H13C13.8284 5.82843 14.5 6.5 14.5 7.32843V12.5C14.5 13.3284 13.8284 14 13 14H3C2.17157 14 1.5 13.3284 1.5 12.5V5.5" stroke="currentColor" stroke-width="1.25" fill="currentColor" fill-opacity="0.15"/></svg>"#
        }
        "recent-folder" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M2 5C2 4.44772 2.44772 4 3 4H5.58579C5.851 4 6.10536 4.10536 6.29289 4.29289L7 5H13C13.5523 5 14 5.44772 14 6V12C14 12.5523 13.5523 13 13 13H3C2.44772 13 2 12.5523 2 12V5Z" fill="currentColor" opacity="0.7"/></svg>"#
        }
        // `FilterBar.svelte`'s `.filter-clear` cross (12-unit box, 1.5
        // stroke; the kit's X is a 24-unit Lucide glyph whose 2px stroke
        // drew 1px at 12px, dimmer than the WebView's, KIT-A-R5).
        "filter-clear" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 12 12" fill="none"><path d="M3 3L9 9M9 3L3 9" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>"#
        }
        // `FilesSidebarView.svelte`'s `.remove-bookmark` cross (12-unit
        // box, 1.25 stroke).
        "remove-x" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 12 12" fill="none"><path d="M3 3L9 9M9 3L3 9" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/></svg>"#
        }
        // `GitGraphCommitRow.svelte`'s `.remote-cloud`: the glyph before a
        // remote-only branch chip's name.
        "graph-remote-cloud" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9" viewBox="0 0 16 16" fill="none"><path d="M4.5 12.5a3 3 0 0 1-.3-6 4 4 0 0 1 7.8-.9 2.9 2.9 0 0 1-.5 5.9z" stroke="currentColor" stroke-width="2"/></svg>"#
        }
        // A textarea's vertical resizer (the SCM message box's grip).
        "resize-grip" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10" fill="none"><path d="M9 3L3 9M9 6.5L6.5 9" stroke="currentColor" stroke-width="1" stroke-linecap="round"/></svg>"#
        }
        // `TabIcon.svelte`: the branch glyph and the plain tab folder.
        "git-branch" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><circle cx="4" cy="3.5" r="1.6" stroke="currentColor" stroke-width="1.3"/><circle cx="4" cy="12.5" r="1.6" stroke="currentColor" stroke-width="1.3"/><circle cx="11.5" cy="3.5" r="1.6" stroke="currentColor" stroke-width="1.3"/><path d="M4 5.1V10.9M11.5 5.1V6.5C11.5 8.2 10 9 8 9H6" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/></svg>"#
        }
        "tab-folder" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M2 3.5C2 2.67 2.67 2 3.5 2H6.17L8 3.83H12.5C13.33 3.83 14 4.5 14 5.33V12.5C14 13.33 13.33 14 12.5 14H3.5C2.67 14 2 13.33 2 12.5V3.5Z" fill="currentColor"/></svg>"#
        }
        // `ProgressDialog.svelte`'s `.operation-icon` marks (14px) and its
        // `.action-btn` cross (12px).
        "operation-complete" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M3 8L6.5 11.5L13 5" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        "operation-error" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><circle cx="8" cy="8" r="6" stroke="currentColor" stroke-width="1.5"/><path d="M8 5V8.5M8 11V11.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>"#
        }
        "operation-cross" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>"#
        }
        "operation-retry" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M2 8C2 4.69 4.69 2 8 2C10.22 2 12.16 3.21 13.2 5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/><path d="M14 8C14 11.31 11.31 14 8 14C5.78 14 3.84 12.79 2.8 11" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/><path d="M13 2V5H10" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/><path d="M3 14V11H6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        // The context menu's check mark (`ContextMenu.svelte`).
        "check" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 12 12" fill="none"><path d="M2.5 6L5 8.5L9.5 3.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        // The context menu's `.submenu-arrow` (8-unit box).
        "submenu-arrow" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8" viewBox="0 0 8 8" fill="none"><path d="M3 1.5L6 4L3 6.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        // The context menu's item glyphs (`ContextMenu.svelte`).
        "menu-open" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M3 2H8L10 4H13C13.5523 4 14 4.44772 14 5V12C14 12.5523 13.5523 13 13 13H3C2.44772 13 2 12.5523 2 12V3C2 2.44772 2.44772 2 3 2Z" stroke="currentColor" stroke-width="1.25"/><path d="M6 8L8 10L10 8" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        "menu-open-with" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><rect x="2" y="2" width="12" height="12" rx="2" stroke="currentColor" stroke-width="1.25"/><path d="M5 8H11M8 5V11" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/></svg>"#
        }
        "menu-wallpaper" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><rect x="2" y="3" width="12" height="10" rx="1" stroke="currentColor" stroke-width="1.25"/><circle cx="5.5" cy="6.5" r="1.5" stroke="currentColor" stroke-width="1"/><path d="M2 11L5 8L7 10L10 7L14 11" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        "menu-cut" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M6 3L3 6L6 9M10 3L13 6L10 9M4 6H12" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        "menu-copy" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><rect x="5" y="5" width="8" height="9" rx="1" stroke="currentColor" stroke-width="1.25"/><path d="M11 5V3C11 2.44772 10.5523 2 10 2H4C3.44772 2 3 2.44772 3 3V11C3 11.5523 3.44772 12 4 12H5" stroke="currentColor" stroke-width="1.25"/></svg>"#
        }
        "menu-copy-path" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M6 3H3V13H11V10M7 3H13V9H7V3Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/><path d="M9 6H11" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/></svg>"#
        }
        "menu-rename" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M3 11.5V13H4.5L11.5 6L10 4.5L3 11.5Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/><path d="M10 4.5L11.5 3L13 4.5L11.5 6L10 4.5Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/></svg>"#
        }
        "menu-delete" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M4 5H12M5 5V13C5 13.5523 5.44772 14 6 14H10C10.5523 14 11 13.5523 11 13V5M6 5V3C6 2.44772 6.44772 2 7 2H9C9.55228 2 10 2.44772 10 3V5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        "menu-hide" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M2 8C2 8 4 4 8 4C12 4 14 8 14 8C14 8 12 12 8 12C4 12 2 8 2 8Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/><path d="M3 3L13 13" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/></svg>"#
        }
        "menu-bookmark" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M4 2V13L8 10L12 13V2H4Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/></svg>"#
        }
        "menu-bookmark-remove" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M4 2V13L8 10L12 13V2H4Z" fill="currentColor" fill-opacity="0.3" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/></svg>"#
        }
        "menu-extract" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><rect x="2" y="2" width="12" height="12" rx="2" stroke="currentColor" stroke-width="1.25"/><path d="M8 5V11M5 8L8 11L11 8" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        "menu-compress" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><rect x="2" y="2" width="12" height="12" rx="2" stroke="currentColor" stroke-width="1.25"/><path d="M8 11V5M5 8L8 5L11 8" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        // `ContextMenu.svelte`'s AI sparkle.
        // `AiColumnDialog.svelte`'s `.header-icon` (20-unit box): a column
        // with a sparkle.
        "ai-column" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" viewBox="0 0 20 20" fill="none"><rect x="2.5" y="3.5" width="15" height="13" rx="2" stroke="currentColor" stroke-width="1.4"/><path d="M12 3.5V16.5" stroke="currentColor" stroke-width="1.4"/><path d="M14.75 7.5L15.3 8.7L16.5 9.25L15.3 9.8L14.75 11L14.2 9.8L13 9.25L14.2 8.7Z" fill="currentColor"/></svg>"#
        }
        "menu-ai" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M8 2.5L9.5 5.5L12.5 7L9.5 8.5L8 11.5L6.5 8.5L3.5 7L6.5 5.5L8 2.5Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/></svg>"#
        }
        // The Trash's contributed actions (`state/trash-location.ts`,
        // drawn by `ContextMenu.svelte` at 1.25px with round joins).
        "menu-trash-restore" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M3 8a5 5 0 1 0 1.5-3.5M3 2.5V5h2.5" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/></svg>"#
        }
        "menu-trash-delete" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M3 4H13M6 4V2H10V4M4 4L5 14H11L12 4M7 6V12M9 6V12" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/></svg>"#
        }
        // `trash.open-system` (`state/trash-location.ts`).
        "menu-trash-open-system" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M9 3H13V7M13 3L7.5 8.5M11 9.5V12.5C11 13 10.5 13.5 10 13.5H3.5C3 13.5 2.5 13 2.5 12.5V6C2.5 5.5 3 5 3.5 5H6.5" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/></svg>"#
        }
        "menu-symlink" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M10 4L4 10M4 4V10H10" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        "menu-paste" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><rect x="4" y="4" width="9" height="10" rx="1" stroke="currentColor" stroke-width="1.25"/><path d="M6 4V3C6 2.44772 6.44772 2 7 2H10C10.5523 2 11 2.44772 11 3V4" stroke="currentColor" stroke-width="1.25"/><path d="M7 8H10M8.5 6.5V9.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/></svg>"#
        }
        "menu-new-folder" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M2 5C2 4.44772 2.44772 4 3 4H5.58579C5.851 4 6.10536 4.10536 6.29289 4.29289L7 5H13C13.5523 5 14 5.44772 14 6V12C14 12.5523 13.5523 13 13 13H3C2.44772 13 2 12.5523 2 12V5Z" stroke="currentColor" stroke-width="1.25"/><path d="M8 7.5V10.5M6.5 9H9.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/></svg>"#
        }
        "menu-new-file" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M4 2H9L13 6V13C13 13.5523 12.5523 14 12 14H4C3.44772 14 3 13.5523 3 13V3C3 2.44772 3.44772 2 4 2Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/><path d="M9 2V6H13" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/></svg>"#
        }
        "menu-terminal" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><rect x="2" y="3" width="12" height="10" rx="1" stroke="currentColor" stroke-width="1.25"/><path d="M4 7L6 9L4 11" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/><path d="M8 11H12" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/></svg>"#
        }
        "menu-details" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M2 4H14M2 8H14M2 12H14" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/></svg>"#
        }
        "menu-list" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M3 4H4M6 4H13M3 8H4M6 8H13M3 12H4M6 12H13" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>"#
        }
        "menu-tiles" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><rect x="2" y="2" width="5" height="5" rx="0.5" stroke="currentColor" stroke-width="1.25"/><rect x="9" y="2" width="5" height="5" rx="0.5" stroke="currentColor" stroke-width="1.25"/><rect x="2" y="9" width="5" height="5" rx="0.5" stroke="currentColor" stroke-width="1.25"/><rect x="9" y="9" width="5" height="5" rx="0.5" stroke="currentColor" stroke-width="1.25"/></svg>"#
        }
        "menu-eye" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M1.5 8C2.8 5.4 5.2 3.5 8 3.5C10.8 3.5 13.2 5.4 14.5 8C13.2 10.6 10.8 12.5 8 12.5C5.2 12.5 2.8 10.6 1.5 8Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/><circle cx="8" cy="8" r="2" stroke="currentColor" stroke-width="1.25"/></svg>"#
        }
        // `ToastOverlay.svelte`'s variant glyphs.
        "toast-cut" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M6 3L3 6L6 9M10 3L13 6L10 9M4 6H12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        "toast-copy" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M4 4H12M4 4V12C4 12.5523 4.44772 13 5 13H11C11.5523 13 12 12.5523 12 12V4M4 4L5 2H11L12 4M7 7V10M9 7V10" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        "toast-error" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><circle cx="8" cy="8" r="6.5" stroke="currentColor" stroke-width="1.25"/><path d="M8 5V8.5M8 11V10.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>"#
        }
        "toast-info" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><circle cx="8" cy="8" r="6.5" stroke="currentColor" stroke-width="1.25"/><path d="M8 7.25V11M8 5V5.25" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>"#
        }
        // `StatusBar.svelte`'s "Names hidden" chip: an eye, struck through.
        "names-hidden" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M2 8C3.4 5.4 5.5 4 8 4C10.5 4 12.6 5.4 14 8C12.6 10.6 10.5 12 8 12C5.5 12 3.4 10.6 2 8Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/><circle cx="8" cy="8" r="2" stroke="currentColor" stroke-width="1.25"/><path d="M3 13L13 3" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/></svg>"#
        }
        "toast-done" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><circle cx="8" cy="8" r="6.5" stroke="currentColor" stroke-width="1.25"/><path d="M5.5 8L7 9.5L10.5 6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        // `NavigationBar.svelte`: the nav buttons and the breadcrumb anchor.
        "nav-back" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M10 13L5 8L10 3" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        "nav-forward" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M6 3L11 8L6 13" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        "nav-up" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M8 13V4M8 4L4 8M8 4L12 8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        "nav-refresh" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M13.5 8C13.5 10.7614 11.2614 13 8.5 13C5.73858 13 3.5 10.7614 3.5 8C3.5 5.23858 5.73858 3 8.5 3C10.5 3 12.2 4.2 13 5.8M13 3V5.8M13 5.8H10.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        "anchor-home" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M8 1.5L14.5 7V14C14.5 14.2761 14.2761 14.5 14 14.5H10V10C10 9.72386 9.77614 9.5 9.5 9.5H6.5C6.22386 9.5 6 9.72386 6 10V14.5H2C1.72386 14.5 1.5 14.2761 1.5 14V7L8 1.5Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/></svg>"#
        }
        "anchor-root" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M3 3.5C3 2.67 3.67 2 4.5 2H7L8.5 3.5H12.5C13.33 3.5 14 4.17 14 5V12C14 12.83 13.33 13.5 12.5 13.5H4.5C3.67 13.5 3 12.83 3 12V3.5Z" stroke="currentColor" stroke-width="1.2" fill="none"/></svg>"#
        }
        // `CaretPicker.svelte`'s `.caret-picker-item` folder (`--icon-folder`
        // at 0.8).
        "caret-folder" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M3 3.5C3 2.67 3.67 2 4.5 2H7L8.5 3.5H12.5C13.33 3.5 14 4.17 14 5V12C14 12.83 13.33 13.5 12.5 13.5H4.5C3.67 13.5 3 12.83 3 12V3.5Z" fill="currentColor" opacity="0.8"/></svg>"#
        }
        // `MillerColumns.svelte`'s `.col-chevron` (a 7-unit box).
        "miller-chevron" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="7" height="7" viewBox="0 0 7 7" fill="none"><path d="M2 1L5 3.5L2 6" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        }
        "win-minimize" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10" fill="none"><path d="M0 5H10" stroke="currentColor" stroke-width="1"/></svg>"#
        }
        "win-maximize" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10" fill="none"><rect x="1" y="1" width="8" height="8" stroke="currentColor" stroke-width="1"/></svg>"#
        }
        "win-restore" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10" fill="none"><rect x="2" y="2" width="6" height="6" stroke="currentColor" stroke-width="1"/><path d="M2 2V1H9V8H8" stroke="currentColor" stroke-width="1"/></svg>"#
        }
        "win-close" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10" fill="none"><path d="M1 1L9 9M9 1L1 9" stroke="currentColor" stroke-width="1" stroke-linecap="round"/></svg>"#
        }
        // Quick Open's downvote button (`QuickOpen.svelte`).
        "downvote" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M9.5 2H5.2C4.6 2 4.1 2.4 4 3l-1.3 5c-.1.6.4 1.2 1 1.2H6l-.5 2.4c-.1.6.2 1.2.8 1.3.3.1.6-.1.8-.4L9.8 9.2h2.5c.6 0 1-.5 1-1V3c0-.6-.4-1-1-1z" fill="currentColor"/></svg>"#
        }
        // `TerminalPanel.svelte`'s header icon and Hide button.
        "terminal" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><rect x="1.5" y="2.5" width="13" height="11" rx="1.5"/><path d="M4 6l2.5 2L4 10"/><path d="M8 10.5h4"/></svg>"#
        }
        "terminal-hide" => {
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M3.5 3.5l9 9m0-9l-9 9"/></svg>"#
        }
        _ => return None,
    })
}

pub fn rgb_hex(c: Rgba) -> String {
    file_icons::hex((c.0, c.1, c.2))
}

/// The artwork rasterised at `device_px` square, from the cache when it is
/// there. `None` when the SVG does not parse (it is cached too, so a broken
/// file is not re-parsed every frame).
pub fn rasterise(art: &Artwork, device_px: u32, cx: &mut App) -> Option<Arc<RenderImage>> {
    let key = (art.key(), device_px.max(1));
    if let Some(hit) = cx.try_global::<IconCache>().and_then(|c| c.0.get(&key)) {
        return hit.clone();
    }
    let renderer = cx.svg_renderer();
    let image = art.svg().and_then(|svg| {
        let parsed = renderer.parse_svg(svg.as_bytes()).ok()?;
        let n = DevicePixels(key.1 as i32);
        renderer
            .render_parsed(&parsed, SvgSize::ExactSize(size(n, n)))
            .ok()
    });
    cx.default_global::<IconCache>()
        .0
        .insert(key, image.clone());
    image
}

/// An entry's icon at `size` design pixels (scaled by zoom): a plugin's
/// artwork for its extension, else the pack's. Each is marked as the
/// WebView marks it (`img.plugin-file-icon`, `data-icon-theme`,
/// `.icon-html`, `.git-repo-folder`, `.linked-folder`) so tests find it in
/// every view.
pub fn entry_icon(
    tokens: &Tokens,
    name: &str,
    is_dir: bool,
    is_git_repo: bool,
    is_symlink: bool,
    size: f32,
    cx: &App,
) -> AnyElement {
    let logical = (size * tokens.scale).round();
    let marked = |id: String, child: AnyElement| {
        div()
            .id(SharedString::from(id))
            .test_support()
            .flex_none()
            .size(px(logical))
            .child(child)
            .into_any_element()
    };
    let entry = match Artwork::for_entry(tokens, name, is_dir, is_git_repo, is_symlink, size, cx) {
        Artwork::Entry(entry) => entry,
        plugin => {
            return marked(
                "plugin-file-icon".into(),
                artwork_image(plugin, logical).into_any_element(),
            )
        }
    };
    let html = entry.is_html();
    let image = marked(
        format!("icon-{}", entry.pack().id()),
        artwork_image(Artwork::Entry(entry), logical).into_any_element(),
    );
    // `MaterialFileIcon.svelte`: in Tiles a file with no artwork of its own
    // draws the label sheet with its extension in white bold (12/48 of the
    // icon for three letters or fewer, 9/48 beyond), baseline at 34/48.
    // The other packs set their labels in the SVG (`EntryArt::svg`).
    if size > 24.0 && tokens.icon_pack == IconPack::Material {
        if let Some(label) = file_icons::large_label(name, is_dir) {
            let font = if label.encode_utf16().count() <= 3 {
                12.0
            } else {
                9.0
            } * logical
                / 48.0;
            let baseline = 34.0 * logical / 48.0;
            return div()
                .relative()
                .flex_none()
                .size(px(logical))
                .child(image)
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        // The line box's baseline sits ~0.8 of the font
                        // below its top.
                        .top(px(baseline - font * 0.8))
                        .h(px(font))
                        .line_height(px(font))
                        .text_center()
                        .text_size(px(font))
                        .font_weight(FontWeight::BOLD)
                        .text_color(white())
                        .child(label.clone().test_text(label)),
                )
                .into_any_element();
        }
    }
    let mark = match (is_dir, FolderDecoration::of(is_symlink, is_git_repo)) {
        _ if html => Some("icon-html"),
        (true, FolderDecoration::Repository) => Some("git-repo-folder"),
        (true, FolderDecoration::Linked) => Some("linked-folder"),
        _ => None,
    };
    match mark {
        Some(mark) => marked(mark.into(), image),
        None => image,
    }
}

/// `art` drawn `logical` pixels square, rasterised for the window's scale.
pub fn artwork_image(art: Artwork, logical: f32) -> impl IntoElement {
    let loader = move |window: &mut Window,
                       cx: &mut App|
          -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let device = (logical * window.scale_factor()).round() as u32;
        rasterise(&art, device, cx).map(Ok)
    };
    img(ImageSource::Custom(Arc::new(loader)))
        .flex_none()
        .size(px(logical))
}

/// `rest`, swapped for `hovered` while `group` is hovered: an SVG whose
/// `currentColor` follows a CSS `:hover`. Children of a `.relative()`,
/// centring element carrying `.group(group)`.
pub fn hover_swap(
    group: impl Into<SharedString>,
    rest: Artwork,
    hovered: Artwork,
    logical: f32,
) -> [AnyElement; 2] {
    let group = group.into();
    [
        div()
            .group_hover(group.clone(), |s| s.invisible())
            .child(artwork_image(rest, logical))
            .into_any_element(),
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .invisible()
            .group_hover(group, |s| s.visible())
            .child(artwork_image(hovered, logical))
            .into_any_element(),
    ]
}

#[cfg(test)]
mod glyph_tests {
    use super::{glyph_svg, silhouette};

    #[test]
    fn a_silhouette_recolours_every_colour_and_keeps_none() {
        let svg = r##"<path fill="#14773f" stroke="#FFF"/><path fill="none" stroke="white"/><g id="#a"/>"##;
        assert_eq!(
            silhouette(svg, "#ffffff"),
            r##"<path fill="#ffffff" stroke="#ffffff"/><path fill="none" stroke="#ffffff"/><g id="#a"/>"##
        );
    }

    /// Every glyph the WebView-parity surfaces draw parses: a broken SVG
    /// would rasterise to nothing, silently.
    #[test]
    fn every_ported_glyph_parses() {
        let names = [
            "dialog-critical",
            "dialog-caution",
            "google-drive",
            "tux",
            "menu-ai",
            "ai-column",
            "menu-trash-restore",
            "menu-trash-delete",
            "menu-trash-open-system",
            "menu-open",
            "menu-open-with",
            "menu-wallpaper",
            "menu-cut",
            "menu-copy",
            "menu-copy-path",
            "menu-rename",
            "menu-delete",
            "menu-hide",
            "menu-bookmark",
            "menu-bookmark-remove",
            "menu-extract",
            "menu-compress",
            "menu-symlink",
            "menu-paste",
            "menu-new-folder",
            "menu-new-file",
            "menu-terminal",
            "menu-details",
            "menu-list",
            "menu-tiles",
            "menu-eye",
            "toast-cut",
            "toast-copy",
            "toast-error",
            "toast-done",
            "toast-info",
            "names-hidden",
            "nav-back",
            "nav-forward",
            "nav-up",
            "nav-refresh",
            "anchor-home",
            "anchor-root",
            "caret-folder",
            "miller-chevron",
            "check",
            "submenu-arrow",
            "operation-complete",
            "operation-error",
            "operation-cross",
            "operation-retry",
            "win-minimize",
            "win-maximize",
            "win-restore",
            "win-close",
        ];
        for name in names {
            let svg = glyph_svg(name).unwrap_or_else(|| panic!("{name} is a glyph"));
            let svg = svg.replace("currentColor", "#123456");
            usvg::Tree::from_str(&svg, &usvg::Options::default())
                .unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        assert!(glyph_svg("no-such-glyph").is_none());
    }
}

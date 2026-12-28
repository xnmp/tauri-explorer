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

use crate::domain::file_icons::pixel::{Picture, Pixel};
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

/// Single-colour glyphs from `assets/ui-glyphs.svg` (plus `static/tux.svg`).
pub fn glyph_svg(name: &str) -> Option<String> {
    if name == "tux" {
        return Some(include_str!("../../../../../static/tux.svg").to_string());
    }
    let (view, attrs, body) = file_icons::symbol(file_icons::Sprite::UiGlyphs, name)?;
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{view}" height="{view}" viewBox="0 0 {view} {view}"{attrs}>{body}</svg>"#
    ))
}

pub fn rgb_hex(c: Rgba) -> String {
    file_icons::hex((c.0, c.1, c.2))
}

/// A chrome glyph in the pixel icons' style, with its side in design pixels.
/// `None` where they have none for `name`.
pub fn pixel_glyph(name: &'static str, color: Rgba) -> Option<(Artwork, f32)> {
    let (svg, side) = file_icons::pixel::glyph(name, color)?;
    let key = format!("pixel:{name}:{}", rgb_hex(color));
    Some((Artwork::Markup { key, svg }, side))
}

/// A picture of the Pixel pack as the theme colours it.
pub fn picture(picture: Picture, tk: &Tokens) -> Artwork {
    Artwork::Entry(EntryArt::Pixel(Pixel::picture(&tk.t, picture)))
}

/// The artwork `name` stands for, `size` design pixels: the Pixel pack's own
/// picture where that pack is on and has one, else the glyph in `color`.
pub fn named_image(name: &'static str, color: Rgba, size: f32, tk: &Tokens) -> AnyElement {
    let picture = Picture::for_glyph(name).filter(|_| tk.icon_pack == IconPack::Pixel);
    let (art, size) = match picture {
        Some(p) => (self::picture(p, tk), 16.),
        None => (glyph(name, color), size),
    };
    artwork_image(art, f32::from(tk.px(size))).into_any_element()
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
    let pack = format!("icon-{}", entry.pack().id());
    let image = match entry {
        // Pixel art draws at a whole multiple of its grid, centred.
        EntryArt::Pixel(_) => {
            let side = file_icons::pixel::whole_size(logical);
            let art = artwork_image(Artwork::Entry(entry), side);
            let centred = div().size_full().flex().items_center().justify_center();
            marked(pack, centred.child(art).into_any_element())
        }
        _ => marked(
            pack,
            artwork_image(Artwork::Entry(entry), logical).into_any_element(),
        ),
    };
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
            "drive-solid",
            "recycle-bin-solid",
            "bookmark-group-solid",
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
            "anchor-wsl-home",
            "anchor-usb",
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

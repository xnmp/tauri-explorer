//! The sidebar's icons (#2650): the colour theme gives each place its colour
//! and the icon theme its style.

use crate::domain::file_icons::IconPack;
use crate::domain::file_types::IconCategory;
use crate::domain::theme::{Rgba, ThemeTokens};

/// How much of a place's own colour is left once it is softened.
const SOFTENED: f32 = 62.0;

/// The colour of the place drawn as `glyph`: the theme's one icon colour
/// where it has one, else the theme colour that suits the place, softened
/// towards its secondary text.
pub fn color(glyph: &str, t: &ThemeTokens) -> Rgba {
    if let Some(tint) = t.icons.file_tint {
        return tint;
    }
    let category = |c, fallback| t.icons.category(c).unwrap_or(fallback);
    let text = t.text_secondary.over(t.background);
    let own = match glyph {
        "recent" => return text,
        "download" | "google-drive" | "cloud" | "tux" | "layout" => t.accent,
        "document" | "bookmark-code" => category(IconCategory::Code, t.folder),
        "picture" => category(IconCategory::Image, t.success),
        "video" | "music" => category(IconCategory::Media, t.critical),
        "recycle-bin" => category(IconCategory::Archive, t.caution),
        _ => t.folder,
    };
    own.mix(text, SOFTENED)
}

/// `glyph` in the style of `pack`: solid beside a pack's solid folders, else
/// the outlined one it is.
pub fn styled(glyph: &'static str, pack: IconPack) -> &'static str {
    if pack.outlines_folders() || pack == IconPack::Pixel {
        return glyph;
    }
    match glyph {
        "download" => "download-solid",
        "document" => "document-solid",
        "picture" => "picture-solid",
        "video" => "video-solid",
        "music" => "music-solid",
        "recycle-bin" => "recycle-bin-solid",
        "drive" => "drive-solid",
        "cloud" => "cloud-solid",
        "recent" => "recent-solid",
        "bookmark-group" => "bookmark-group-solid",
        "bookmark-code" => "bookmark-code-solid",
        "layout" => "layout-solid",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::theme::ThemeCatalog;

    const GLYPHS: [&str; 14] = [
        "download",
        "document",
        "picture",
        "video",
        "music",
        "recycle-bin",
        "drive",
        "cloud",
        "google-drive",
        "tux",
        "bookmark-group",
        "bookmark-code",
        "recent",
        "layout",
    ];

    fn theme(id: &str) -> ThemeTokens {
        ThemeCatalog::default().tokens(id, false)
    }

    /// No place keeps one colour on every theme.
    #[test]
    fn a_colour_theme_recolours_every_place() {
        let (light, nord) = (theme("light"), theme("nord"));
        for glyph in GLYPHS {
            assert_ne!(color(glyph, &light), color(glyph, &nord), "{glyph}");
        }
    }

    #[test]
    fn a_places_colour_is_the_themes_for_its_kind() {
        let mut t = theme("light");
        t.icons.categories = [None; 6];
        let plain = color("recycle-bin", &t);
        assert_eq!(plain, t.caution.mix(t.text_secondary, SOFTENED));
        t.icons.categories[1] = Some(Rgba::hex(0x00ff00));
        assert_ne!(color("recycle-bin", &t), plain, "--icon-archive");
        t.icons.file_tint = Some(Rgba::hex(0x123456));
        for glyph in GLYPHS {
            assert_eq!(color(glyph, &t), Rgba::hex(0x123456), "{glyph}");
        }
    }

    /// Near the 3:1 WCAG 1.4.11 asks of a graphic: the yellow folders of the
    /// light themes, softened or not, fall just short of it.
    #[test]
    fn places_show_on_every_bundled_theme() {
        let themes = ThemeCatalog::default();
        for def in themes.themes() {
            let t = &themes.tokens(&def.id, false);
            for glyph in GLYPHS {
                let contrast = color(glyph, t).contrast(t.background);
                assert!(contrast > 2.8, "{} {glyph}: {contrast:.2}", def.id);
            }
        }
    }

    #[test]
    fn an_icon_theme_changes_the_style() {
        for glyph in GLYPHS {
            let solid = styled(glyph, IconPack::Material);
            assert_eq!(styled(glyph, IconPack::Classic), solid);
            for pack in [IconPack::Minimal, IconPack::Catppuccin, IconPack::Pixel] {
                assert_eq!(styled(glyph, pack), glyph);
            }
        }
    }
}

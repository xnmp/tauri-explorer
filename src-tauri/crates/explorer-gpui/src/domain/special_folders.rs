//! Special folder badges, ported from `src/lib/domain/special-folders.ts`
//! (#1491, #1527): well-known directory names get a kind, drawn as a small
//! corner badge on the ordinary folder. The folder itself is never
//! recoloured. Only the Material pack's variant is ported (the shell has no
//! other icon packs).

/// A special folder kind, named as the WebView names it (`SpecialFolderKind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpecialFolderKind {
    Src,
    Lib,
    App,
    Components,
    Tests,
    Docs,
    Node,
    Git,
    Github,
    Vscode,
    Config,
    Scripts,
    Assets,
    Images,
    Public,
    Dist,
    Packages,
    Utils,
    Styles,
    Api,
    Types,
    Docker,
    Temp,
    Fonts,
    Audio,
    Video,
    Download,
    Gdrive,
}

use SpecialFolderKind as K;

/// `KINDS`: the names (matched case-insensitively) and badge hue per kind,
/// in the WebView's order.
pub const KINDS: &[(SpecialFolderKind, &[&str], u32)] = &[
    (K::Src, &["src", "source", "sources"], 0x4caf50),
    (K::Lib, &["lib", "libs", "library", "libraries"], 0xafb42b),
    (K::App, &["app", "apps"], 0xef5350),
    (
        K::Components,
        &["components", "component", "widgets"],
        0x7cb342,
    ),
    (
        K::Tests,
        &[
            "test",
            "tests",
            "__tests__",
            "__test__",
            "spec",
            "specs",
            "e2e",
        ],
        0x00a693,
    ),
    (
        K::Docs,
        &["doc", "docs", "documentation", "documents"],
        0x0288d1,
    ),
    (K::Node, &["node_modules"], 0x8bc34a),
    (K::Git, &[".git"], 0xf4511e),
    (K::Github, &[".github"], 0x607d8b),
    (K::Vscode, &[".vscode"], 0x1e88e5),
    (
        K::Config,
        &["config", "configs", "configuration", ".config", "settings"],
        0x00acc1,
    ),
    (K::Scripts, &["scripts", "script"], 0x5c6bc0),
    (
        K::Assets,
        &["assets", "asset", "resources", "res"],
        0xffa000,
    ),
    (
        K::Images,
        &[
            "images",
            "image",
            "img",
            "imgs",
            "pictures",
            "photos",
            "screenshots",
        ],
        0x26a69a,
    ),
    (K::Public, &["public", "static", "www"], 0x039be5),
    (
        K::Dist,
        &["dist", "build", "out", "output", "target"],
        0xe53935,
    ),
    (K::Packages, &["packages", "crates", "vendor"], 0x8d6e63),
    (
        K::Utils,
        &["utils", "util", "utilities", "helpers", "helper"],
        0x78909c,
    ),
    (
        K::Styles,
        &["styles", "style", "css", "scss", "themes"],
        0xec407a,
    ),
    (K::Api, &["api", "apis"], 0xfbc02d),
    (K::Types, &["types", "typings", "@types"], 0x1976d2),
    (K::Docker, &["docker", ".docker", ".devcontainer"], 0x0097a7),
    (K::Temp, &["temp", "tmp", "cache", ".cache"], 0x757575),
    (K::Fonts, &["fonts", "font"], 0xe57373),
    (K::Audio, &["music", "audio", "sounds", "sound"], 0xab47bc),
    (K::Video, &["videos", "video", "movies"], 0xff7043),
    (K::Download, &["downloads", "download"], 0x43a047),
    (
        K::Gdrive,
        &[
            "google drive",
            "googledrive",
            "google-drive",
            "gdrive",
            "my drive",
        ],
        0x1e88e5,
    ),
];

/// GVfs names each Google Drive mount root `google-drive:host=<domain>…`
/// (`GVFS_GOOGLE_DRIVE_ROOT`).
const GVFS_GOOGLE_DRIVE_ROOT: &str = "google-drive:host=";

/// The special kind for a directory name, or `None` for an ordinary folder
/// (`getSpecialFolderKind`).
pub fn special_folder_kind(name: &str) -> Option<SpecialFolderKind> {
    let lower = name.to_lowercase();
    KINDS
        .iter()
        .find(|(_, names, _)| names.contains(&lower.as_str()))
        .map(|(kind, _, _)| *kind)
        .or_else(|| {
            lower
                .strip_prefix(GVFS_GOOGLE_DRIVE_ROOT)
                .is_some_and(|rest| !rest.is_empty())
                .then_some(K::Gdrive)
        })
}

impl SpecialFolderKind {
    /// The kind's badge hue (`specialFolderHue`).
    pub fn hue(self) -> u32 {
        KINDS
            .iter()
            .find(|(kind, _, _)| *kind == self)
            .map(|(_, _, hue)| *hue)
            .expect("every kind is in KINDS")
    }

    /// Per-stroke hues for a three-stroke glyph (`PALETTES`).
    pub fn palette(self) -> Option<[u32; 3]> {
        (self == K::Gdrive).then_some([0x43a047, 0xffb300, 0x1e88e5])
    }

    /// The kind's glyph, a 24-unit stroked SVG from `icons/folder-glyphs/`.
    pub fn glyph_svg(self) -> &'static str {
        macro_rules! glyph {
            ($name:literal) => {
                include_str!(concat!(
                    "../../../../../src/lib/components/icons/folder-glyphs/",
                    $name,
                    ".svg"
                ))
            };
        }
        match self {
            K::Src => glyph!("src"),
            K::Lib => glyph!("lib"),
            K::App => glyph!("app"),
            K::Components => glyph!("components"),
            K::Tests => glyph!("tests"),
            K::Docs => glyph!("docs"),
            K::Node => glyph!("node"),
            K::Git => glyph!("git"),
            K::Github => glyph!("github"),
            K::Vscode => glyph!("vscode"),
            K::Config => glyph!("config"),
            K::Scripts => glyph!("scripts"),
            K::Assets => glyph!("assets"),
            K::Images => glyph!("images"),
            K::Public => glyph!("public"),
            K::Dist => glyph!("dist"),
            K::Packages => glyph!("packages"),
            K::Utils => glyph!("utils"),
            K::Styles => glyph!("styles"),
            K::Api => glyph!("api"),
            K::Types => glyph!("types"),
            K::Docker => glyph!("docker"),
            K::Temp => glyph!("temp"),
            K::Fonts => glyph!("fonts"),
            K::Audio => glyph!("audio"),
            K::Video => glyph!("video"),
            K::Download => glyph!("download"),
            K::Gdrive => glyph!("gdrive"),
        }
    }
}

/// A badge's backing square and glyph square, in the folder's viewBox units
/// (`SpecialFolderBadgeBox`, `folder` surface).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BadgeBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub rx: f32,
    pub ring: f32,
    pub glyph_x: f32,
    pub glyph_y: f32,
    pub glyph_w: f32,
}

const fn badge_box(x: f32, y: f32, w: f32, rx: f32, ring: f32, inset: f32) -> BadgeBox {
    BadgeBox {
        x,
        y,
        w,
        rx,
        ring,
        glyph_x: x + inset,
        glyph_y: y + inset,
        glyph_w: w - 2.0 * inset,
    }
}

/// The bottom-left badge on the 18-unit small or 48-unit large folder.
pub fn folder_badge_box(large: bool) -> BadgeBox {
    if large {
        badge_box(1.25, 27.75, 19.0, 5.0, 1.5, 1.75)
    } else {
        badge_box(0.75, 8.25, 9.0, 2.5, 1.0, 0.6)
    }
}

/// The badge as an SVG fragment for the folder's own `<svg>`
/// (`SpecialFolderArt.svelte`, Material variant): a `surface` square ringed
/// in `ink`, with the kind's glyph stroked in `ink` (or its palette).
pub fn badge_svg(kind: SpecialFolderKind, large: bool, ink: &str, surface: &str) -> String {
    let b = folder_badge_box(large);
    let stroke = if large { 2.2 } else { 3.2 };
    let glyph = kind.glyph_svg();
    // Strip the glyph's outer <svg …> and </svg>, keeping its presentation
    // attributes on a group scaled from its 24-unit box into the badge.
    let open_end = glyph.find('>').map_or(0, |i| i + 1);
    let inner = glyph[open_end..]
        .trim_end()
        .trim_end_matches("</svg>")
        .to_string();
    let inner = match kind.palette() {
        Some([a, b2, c]) => inner
            .replace("var(--special-folder-glyph-a, currentColor)", &hex24(a))
            .replace("var(--special-folder-glyph-b, currentColor)", &hex24(b2))
            .replace("var(--special-folder-glyph-c, currentColor)", &hex24(c)),
        None => inner,
    };
    let inner = crate::domain::file_icons::resolve_css_vars(&inner).replace("currentColor", ink);
    format!(
        r#"<g><rect x="{x}" y="{y}" width="{w}" height="{w}" rx="{rx}" fill="{surface}" stroke="{ink}" stroke-width="{ring}"/><g transform="translate({gx} {gy}) scale({s})" fill="none" stroke="{ink}" stroke-width="{stroke}" stroke-linecap="round" stroke-linejoin="round">{inner}</g></g>"#,
        x = b.x,
        y = b.y,
        w = b.w,
        rx = b.rx,
        ring = b.ring,
        gx = b.glyph_x,
        gy = b.glyph_y,
        s = b.glyph_w / 24.0,
    )
}

fn hex24(rgb: u32) -> String {
    format!("#{rgb:06x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_table_matches_the_webview() {
        // One row per kind, in order; every name resolves to its own kind.
        assert_eq!(KINDS.len(), 28);
        for (kind, names, _) in KINDS {
            for name in *names {
                assert_eq!(special_folder_kind(name), Some(*kind), "{name}");
            }
        }
        // Spot checks against special-folders.ts.
        assert_eq!(special_folder_kind("assets"), Some(K::Assets));
        assert_eq!(special_folder_kind("docs"), Some(K::Docs));
        assert_eq!(special_folder_kind("src"), Some(K::Src));
        assert_eq!(special_folder_kind("target"), Some(K::Dist));
        assert_eq!(special_folder_kind("crates"), Some(K::Packages));
        assert_eq!(special_folder_kind("e2e"), Some(K::Tests));
        assert_eq!(special_folder_kind("Pictures"), Some(K::Images));
        assert_eq!(special_folder_kind("Music"), Some(K::Audio));
        assert_eq!(K::Src.hue(), 0x4caf50);
        assert_eq!(K::Gdrive.hue(), 0x1e88e5);
    }

    #[test]
    fn no_name_belongs_to_two_kinds() {
        let mut seen = std::collections::HashSet::new();
        for (_, names, _) in KINDS {
            for name in *names {
                assert!(seen.insert(*name), "{name} is listed twice");
                assert_eq!(*name, name.to_lowercase(), "names are stored lower-case");
            }
        }
    }

    #[test]
    fn ordinary_and_degenerate_names_are_not_special() {
        for name in [
            "",
            ".",
            "notes",
            "srcs",
            " src",
            "src ",
            "google-drive:host=",
            &"a".repeat(10_000),
        ] {
            assert_eq!(special_folder_kind(name), None, "{name:?}");
        }
        assert_eq!(special_folder_kind("SRC"), Some(K::Src), "case-insensitive");
        assert_eq!(
            special_folder_kind("google-drive:host=gmail.com,user=me"),
            Some(K::Gdrive),
            "GVfs Drive roots"
        );
    }

    #[test]
    fn every_badge_parses_at_both_sizes() {
        let opts = usvg::Options::default();
        for (kind, _, _) in KINDS {
            for large in [false, true] {
                let svg = crate::domain::file_icons::folder_svg(
                    large,
                    "#e8a800",
                    crate::domain::file_icons::FolderDecoration::None,
                    "#f5f5f7",
                    Some(&badge_svg(*kind, large, "#2f6b31", "#f5f5f7")),
                );
                assert!(!svg.contains("var("), "{kind:?}: unresolved CSS var");
                assert!(!svg.contains("currentColor"), "{kind:?}: unpainted stroke");
                usvg::Tree::from_str(&svg, &opts).unwrap_or_else(|e| panic!("{kind:?}: {e}"));
            }
        }
    }

    #[test]
    fn the_drive_glyph_keeps_its_three_colours() {
        let svg = badge_svg(K::Gdrive, false, "#000000", "#ffffff");
        for hue in ["#43a047", "#ffb300", "#1e88e5"] {
            assert!(svg.contains(hue), "{hue} in {svg}");
        }
    }

    #[test]
    fn badges_sit_in_the_bottom_left_inside_the_folder() {
        for (large, view) in [(false, 18.0), (true, 48.0)] {
            let b = folder_badge_box(large);
            assert!(b.x >= 0.0 && b.y + b.w <= view, "{b:?} inside {view}");
            assert!(b.x + b.w <= view / 2.0 + 1.0, "left half: {b:?}");
            assert!(b.y >= view / 2.0 - 1.0, "bottom half: {b:?}");
            assert!(b.glyph_w > 0.0 && b.glyph_x > b.x);
        }
    }
}

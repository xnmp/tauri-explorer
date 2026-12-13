//! The icon packs (`FileIcon.svelte`, `FolderIcon.svelte`,
//! `MaterialFileIcon.svelte`, `CatppuccinFileIcon.svelte`,
//! `icons/LargeFileArt.svelte`, `domain/icon-themes.ts`): which pack draws,
//! which shared artwork file an entry takes in it, and the SVG composed from
//! that file with the theme's paint, text labels and baked shadow. The
//! artwork is the WebView's own per-glyph files under
//! `components/icons/{material,classic,minimal,catppuccin}/`, read at build
//! time, never copied.

use super::{
    extension_label, file_identity, folder_svg, hex, material_svg, resolve_css_vars_with,
    svg_parts, xml_escape, FolderDecoration, RepositoryGlyph,
};
use crate::domain::file_types::{self, IconCategory};
use crate::domain::special_folders::{self, SpecialFolderKind};
use crate::domain::theme::{Rgba, ThemeTokens};

/// An icon pack (`IconPack`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconPack {
    Material,
    Classic,
    Minimal,
    Catppuccin,
}

impl IconPack {
    pub fn id(self) -> &'static str {
        match self {
            IconPack::Material => "material",
            IconPack::Classic => "classic",
            IconPack::Minimal => "minimal",
            IconPack::Catppuccin => "catppuccin",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Some(match id {
            "material" => IconPack::Material,
            "classic" => IconPack::Classic,
            "minimal" => IconPack::Minimal,
            "catppuccin" => IconPack::Catppuccin,
            _ => return None,
        })
    }
}

/// The Switch Icon Theme... rows (`ICON_THEMES`, `icon-theme-options.ts`):
/// id, name and description.
pub const ICON_THEMES: &[(&str, &str, &str)] = &[
    (
        "material",
        "Material",
        "Colorful language logos and file symbols",
    ),
    (
        "classic",
        "Classic",
        "Familiar folders and labeled documents",
    ),
    (
        "minimal",
        "Minimal",
        "Quiet outlines and monochrome file symbols",
    ),
    (
        "catppuccin",
        "Catppuccin",
        "Soft pastel symbols, with light and dark palettes",
    ),
    (
        "default",
        "Follow Color Theme",
        "Use the color theme\u{2019}s suggested icons; Material otherwise",
    ),
];

/// The pack drawn for the `iconTheme` choice (`resolveIconTheme`): a pack
/// is itself; `default` (or a value no pack names) follows the colour
/// theme's `--theme-icon-pack` suggestion, whose legacy `default` meant the
/// original Classic family, and anything else is Material.
pub fn resolve_icon_theme(choice: &str, suggestion: &str) -> IconPack {
    if let Some(pack) = IconPack::parse(choice) {
        return pack;
    }
    let id = suggestion.trim();
    let id = id.strip_prefix(['"', '\'']).unwrap_or(id);
    let id = id.strip_suffix(['"', '\'']).unwrap_or(id);
    IconPack::parse(id).unwrap_or(if id == "default" {
        IconPack::Classic
    } else {
        IconPack::Material
    })
}

/// The theme's icon paint (`--icon-file-tint`, the per-category
/// `--icon-<category>` colours, all unset in most themes) and its
/// `--theme-icon-pack` suggestion, resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IconColors {
    pub file_tint: Option<Rgba>,
    pub image: Option<Rgba>,
    pub archive: Option<Rgba>,
    pub code: Option<Rgba>,
    pub media: Option<Rgba>,
    pub executable: Option<Rgba>,
    pub document: Option<Rgba>,
    pub suggestion: IconPack,
}

impl IconColors {
    /// A theme that sets none of them (the bundled light and dark).
    pub const UNSET: IconColors = IconColors {
        file_tint: None,
        image: None,
        archive: None,
        code: None,
        media: None,
        executable: None,
        document: None,
        suggestion: IconPack::Material,
    };

    /// `var(--icon-file-tint, var(--icon-<category>))`: unset when both are.
    fn tint(&self, category: Category, folder: Rgba) -> Option<Rgba> {
        self.file_tint.or(match category {
            Category::Folder => Some(folder),
            Category::Code => self.code,
            Category::Document => self.document,
            Category::Image => self.image,
            Category::Archive => self.archive,
            Category::Media => self.media,
            Category::Executable => self.executable,
        })
    }
}

/// A Material identity's paint category (`CATEGORIES`,
/// `file-icon-identity.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Folder,
    Code,
    Document,
    Image,
    Archive,
    Media,
    Executable,
}

pub fn identity_category(identity: &str) -> Category {
    match identity {
        "folder" => Category::Folder,
        "markdown" | "pdf" | "word" | "spreadsheet" | "presentation" | "database" | "font"
        | "shortcut" | "text" | "file" | "file-label" => Category::Document,
        "image" => Category::Image,
        "archive" => Category::Archive,
        "audio" | "video" => Category::Media,
        "executable" => Category::Executable,
        _ => Category::Code,
    }
}

/// What an entry draws in a pack, with every colour resolved: cheap to
/// build per row, and its `Debug` form names everything that changes its
/// pixels, so it keys the rasterised-icon cache. [`EntryArt::svg`] composes
/// the SVG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryArt {
    /// A Material file, recoloured by the theme's `--icon-pack-tint` when it
    /// sets one.
    Material {
        id: &'static str,
        tint: Option<String>,
    },
    /// One Classic or Minimal artwork file in `color`, with its text label
    /// and, at 64px, its baked shadow.
    Glyph(Glyph),
    /// The Material, Classic or Minimal folder.
    Folder(Folder),
    /// A Catppuccin file or folder.
    Catppuccin(Catppuccin),
}

/// An artwork file: its pack directory and name (`classic/badge.svg`).
pub type ArtFile = (&'static str, &'static str);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Glyph {
    /// Classic or Minimal (Minimal draws Classic's video and html glyphs).
    pub pack: IconPack,
    pub file: ArtFile,
    pub color: String,
    /// The 64px baked shadow (`.baked-icon-shadow`): 16px draws none.
    pub shadow: bool,
    pub label: Option<Label>,
}

/// A text overlay (`FileIcon.svelte`, `LargeFileArt.svelte`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub style: LabelStyle,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LabelStyle {
    /// The TS/JS badge's letters in their ink; not in the shadow.
    Badge {
        ink: String,
    },
    /// The 16px language square.
    LangSmall,
    /// The 16px labelled document.
    DocumentSmall,
    /// The 64px language, code and document art (in the shadow too).
    Lang,
    Code,
    Document,
    /// Minimal's 64px file (it has no shadow).
    Minimal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub pack: IconPack,
    pub large: bool,
    pub fill: String,
    pub decoration: FolderDecoration,
    /// The repository glyph's ink: the knocked-out background on a filled
    /// folder, the Git colour on an outline one.
    pub ink: String,
    pub badge: Option<(SpecialFolderKind, special_folders::BadgePaint)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catppuccin {
    /// The sprite symbol: a Material identity or `folder`.
    pub id: &'static str,
    pub large: bool,
    pub light: bool,
    /// `--icon-pack-tint`: every accent stroke when the theme tints.
    pub tint: Option<String>,
    /// `--folder-tint`: a folder's outline (the Git colour for a repository).
    pub folder: Option<String>,
    pub decoration: FolderDecoration,
    /// A special folder's badge: its kind, backing surface and the theme's
    /// file tint (which flattens the glyph's own accents).
    pub badge: Option<(SpecialFolderKind, String, Option<String>)>,
    /// `--icon-link-arrow, var(--icon-folder)` and `--icon-git-badge`.
    pub link: String,
    pub git: String,
}

/// `classic/languages.json`: extension → language id and colour, the ids
/// drawn with their own brand glyph, and the lettered badges.
struct Languages {
    languages: std::collections::HashMap<String, (String, String)>,
    brands: Vec<String>,
    badges: std::collections::HashMap<String, (String, String)>,
}

fn languages() -> &'static Languages {
    static LANGUAGES: std::sync::OnceLock<Languages> = std::sync::OnceLock::new();
    LANGUAGES.get_or_init(|| {
        let json: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../../src/lib/components/icons/classic/languages.json"
        ))
        .expect("languages.json parses");
        let pairs = |key: &str, a: &str, b: &str| {
            json[key]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| {
                    let s = |f: &str| v[f].as_str().unwrap_or_default().to_string();
                    (k.clone(), (s(a), s(b)))
                })
                .collect()
        };
        Languages {
            languages: pairs("languages", "id", "color"),
            brands: json["brands"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            badges: pairs("badges", "text", "ink"),
        }
    })
}

macro_rules! art {
    ($dir:literal, $($name:literal),* $(,)?) => {
        |name: &str| -> Option<&'static str> {
            Some(match name {
                $($name => include_str!(concat!(
                    "../../../../../../src/lib/components/icons/", $dir, "/", $name, ".svg"
                )),)*
                _ => return None,
            })
        }
    };
}

/// An artwork file's text.
pub fn artwork((dir, name): ArtFile) -> Option<&'static str> {
    match dir {
        "classic" => art!(
            "classic",
            "archive",
            "archive-small",
            "badge",
            "code",
            "code-label",
            "code-small",
            "css",
            "document",
            "document-label",
            "document-label-small",
            "document-small",
            "executable",
            "executable-small",
            "html",
            "image",
            "image-small",
            "lang",
            "lang-small",
            "media",
            "media-small",
            "python",
            "video",
        )(name),
        "minimal" => art!("minimal", "file", "file-small", "folder", "folder-small")(name),
        "catppuccin" => art!(
            "catppuccin",
            "typescript",
            "javascript",
            "react-ts",
            "react-js",
            "python",
            "rust",
            "go",
            "java",
            "ruby",
            "c",
            "cpp",
            "csharp",
            "swift",
            "kotlin",
            "php",
            "lua",
            "html",
            "css",
            "sass",
            "json",
            "yaml",
            "markdown",
            "svelte",
            "vue",
            "shell",
            "config",
            "git",
            "docker",
            "image",
            "archive",
            "audio",
            "video",
            "pdf",
            "word",
            "spreadsheet",
            "presentation",
            "database",
            "font",
            "executable",
            "shortcut",
            "text",
            "code",
            "file",
            "folder",
            "folder-src",
            "folder-lib",
            "folder-app",
            "folder-components",
            "folder-tests",
            "folder-docs",
            "folder-node",
            "folder-git",
            "folder-github",
            "folder-vscode",
            "folder-config",
            "folder-scripts",
            "folder-assets",
            "folder-images",
            "folder-public",
            "folder-dist",
            "folder-packages",
            "folder-utils",
            "folder-styles",
            "folder-api",
            "folder-types",
            "folder-docker",
            "folder-temp",
            "folder-fonts",
            "folder-audio",
            "folder-video",
            "folder-download",
            "folder-gdrive",
        )(name),
        _ => None,
    }
}

/// Catppuccin's dark (Mocha) and light (Latte) palettes
/// (`CatppuccinFileIcon.svelte`'s `--ctp-*`).
const CATPPUCCIN: &[(&str, u32, u32)] = &[
    ("blue", 0x89b4fa, 0x1e66f5),
    ("sapphire", 0x74c7ec, 0x209fb5),
    ("sky", 0x89dceb, 0x04a5e5),
    ("red", 0xf38ba8, 0xd20f39),
    ("peach", 0xfab387, 0xfe640b),
    ("yellow", 0xf9e2af, 0xdf8e1d),
    ("green", 0xa6e3a1, 0x40a02b),
    ("mauve", 0xcba6f7, 0x8839ef),
    ("pink", 0xf5c2e7, 0xea76cb),
    ("text", 0xcdd6f4, 0x4c4f69),
    ("flamingo", 0xf2cdcd, 0xdd7878),
    ("maroon", 0xeba0ac, 0xe64553),
    ("teal", 0x94e2d5, 0x179299),
    ("overlay1", 0x7f849c, 0x8c8fa1),
];

/// A Catppuccin palette colour by name.
pub fn catppuccin_color(name: &str, light: bool) -> Option<String> {
    CATPPUCCIN
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|&(_, dark, lite)| format!("#{:06x}", if light { lite } else { dark }))
}

/// Catppuccin artwork with its `var(--vscode-ctp-<name>)` strokes painted:
/// `text` takes `folder`, else `tint`; every other accent `tint`; unset,
/// the palette's own colour.
fn paint_catppuccin(svg: &str, light: bool, tint: Option<&str>, folder: Option<&str>) -> String {
    resolve_css_vars_with(svg, &|name| {
        let ctp = name.strip_prefix("--vscode-ctp-")?;
        let own = if ctp == "text" { folder.or(tint) } else { tint };
        own.map(str::to_string)
            .or_else(|| catppuccin_color(ctp, light))
    })
}

/// A Catppuccin special folder's glyph: its artwork without the shared
/// folder outline (`catppuccinFolderGlyph`, `build-icon-sprites.mjs`), the
/// first `<path>` stroked in the text colour whose path starts at (4.5,
/// 4.5). `None` when the artwork lacks that outline.
pub fn catppuccin_folder_glyph(svg: &str) -> Option<String> {
    let mut from = 0;
    while let Some(start) = svg[from..].find("<path").map(|i| i + from) {
        let end = start + svg[start..].find('>')? + 1;
        let tag = &svg[start..end];
        let d = tag
            .split_once(" d=\"")
            .map(|(_, rest)| rest.trim_start_matches('M').trim_start());
        let outline = tag.ends_with("/>")
            && tag.contains(r#"stroke="var(--vscode-ctp-text)""#)
            && d.is_some_and(|d| d.starts_with("4.5 4.5") || d.starts_with("4.5,4.5"));
        if outline {
            let rest = svg[end..].trim_start();
            return Some(format!("{}{}", &svg[..start], rest));
        }
        from = end;
    }
    None
}

impl EntryArt {
    /// What `name` draws in `pack` with theme `t` (`FileIcon.svelte`'s
    /// dispatch). `large` is the 64px (Tiles) art; a file link passes its
    /// target's name (`symlink::icon_name`).
    pub fn of(
        pack: IconPack,
        t: &ThemeTokens,
        name: &str,
        is_dir: bool,
        decoration: FolderDecoration,
        large: bool,
    ) -> EntryArt {
        let c = &t.icons;
        let decoration = if is_dir {
            decoration
        } else {
            FolderDecoration::None
        };
        let special = (is_dir && decoration == FolderDecoration::None)
            .then(|| special_folders::special_folder_kind(name))
            .flatten();
        match pack {
            IconPack::Catppuccin => {
                let id = if is_dir {
                    "folder"
                } else {
                    file_identity(name)
                };
                let folder = is_dir.then_some(match decoration {
                    FolderDecoration::Repository => t.git_badge,
                    _ => t.folder,
                });
                EntryArt::Catppuccin(Catppuccin {
                    id,
                    large,
                    light: !t.dark,
                    tint: c.tint(identity_category(id), t.folder).map(rgb),
                    folder: folder.map(rgb),
                    decoration,
                    badge: special.map(|kind| (kind, rgb(t.background), c.file_tint.map(rgb))),
                    link: rgb(t.folder),
                    git: rgb(t.git_badge),
                })
            }
            _ if is_dir => {
                let (fill, ink) = match (decoration, pack) {
                    (FolderDecoration::Repository, IconPack::Minimal) => (t.git_badge, t.git_badge),
                    (FolderDecoration::Repository, _) => (t.git_badge, t.git_badge_glyph),
                    _ => (t.folder, t.background),
                };
                let badge = special.map(|kind| {
                    let paint = if pack == IconPack::Minimal {
                        special_folders::BadgePaint::minimal(large, rgb(fill), rgb(t.background))
                    } else {
                        special_folders::BadgePaint::tinted(
                            kind,
                            large,
                            c.file_tint,
                            t.text_primary.over(t.background),
                            rgb(t.background),
                        )
                    };
                    (kind, paint)
                });
                EntryArt::Folder(Folder {
                    pack,
                    large,
                    fill: rgb(fill),
                    decoration,
                    ink: rgb(ink),
                    badge,
                })
            }
            IconPack::Material => {
                let id = file_identity(name);
                let id = if large && super::large_label(name, false).is_some() {
                    "file-label"
                } else {
                    id
                };
                EntryArt::Material {
                    id,
                    tint: c.tint(identity_category(id), t.folder).map(rgb),
                }
            }
            IconPack::Classic | IconPack::Minimal => {
                EntryArt::Glyph(file_glyph(pack == IconPack::Minimal, t, name, large))
            }
        }
    }

    /// The composed SVG, colours resolved; `None` when an artwork file is
    /// missing.
    pub fn svg(&self) -> Option<String> {
        match self {
            EntryArt::Material { id, tint } => {
                let svg = material_svg(id)?;
                Some(resolve_css_vars_with(svg, &|name| {
                    (name == "--icon-pack-tint").then(|| tint.clone()).flatten()
                }))
            }
            EntryArt::Glyph(g) => g.svg(),
            EntryArt::Folder(f) => Some(folder_svg(
                f.pack,
                f.large,
                &f.fill,
                f.decoration,
                &f.ink,
                f.badge
                    .as_ref()
                    .map(|(kind, paint)| special_folders::badge_svg(*kind, f.large, paint))
                    .as_deref(),
            )),
            EntryArt::Catppuccin(c) => c.svg(),
        }
    }

    /// The pack that drew it (`data-icon-theme`).
    pub fn pack(&self) -> IconPack {
        match self {
            EntryArt::Material { .. } => IconPack::Material,
            EntryArt::Glyph(g) => g.pack,
            EntryArt::Folder(f) => f.pack,
            EntryArt::Catppuccin(_) => IconPack::Catppuccin,
        }
    }

    /// Whether this is the web-document glyph (`.icon-html`, #821).
    pub fn is_html(&self) -> bool {
        match self {
            EntryArt::Material { id, .. } | EntryArt::Catppuccin(Catppuccin { id, .. }) => {
                *id == "html"
            }
            EntryArt::Glyph(g) => g.file == ("classic", "html"),
            EntryArt::Folder(_) => false,
        }
    }
}

fn rgb(c: Rgba) -> String {
    hex((c.0, c.1, c.2))
}

/// The brand glyphs `classic/` holds (`brands` in `languages.json`).
const BRAND_FILES: [&str; 2] = ["python", "css"];

/// Classic's or Minimal's file (`FileIcon.svelte` after the plugin,
/// Material and Catppuccin branches).
fn file_glyph(minimal: bool, t: &ThemeTokens, name: &str, large: bool) -> Glyph {
    let c = &t.icons;
    let ext = file_types::extension(name);
    let langs = languages();
    let lang = langs.languages.get(&ext);
    let label = extension_label(name, false);
    // `minimalColor`: the tint, else the secondary text colour.
    let ink = rgb(c.file_tint.unwrap_or(t.text_secondary));
    // `.icon-<kind>`: `var(--icon-file-tint, var(--icon-<kind>))`, else the
    // row's own colour (`getFileIconColor`), which it inherits.
    let tinted = |own: Option<Rgba>| {
        c.file_tint
            .or(own)
            .map(rgb)
            .or_else(|| file_types::icon_color(name, false).map(str::to_string))
            .unwrap_or_else(|| "#6d6d6d".into())
    };
    let pack = if minimal {
        IconPack::Minimal
    } else {
        IconPack::Classic
    };
    let glyph = |file: &'static str, color: String, label: Option<Label>| Glyph {
        pack,
        file: ("classic", file),
        color,
        shadow: large,
        label,
    };
    if file_types::is_video(&ext) {
        return glyph("video", if minimal { ink } else { tinted(c.media) }, None);
    }
    if let Some((id, color)) = lang.filter(|_| !minimal) {
        if let Some(brand) = langs.brands.iter().find(|b| *b == id) {
            if let Some(file) = BRAND_FILES.iter().find(|f| *f == brand) {
                return glyph(file, color.clone(), None);
            }
        }
        if let Some((text, ink)) = langs.badges.get(id) {
            let label = Label {
                style: LabelStyle::Badge { ink: ink.clone() },
                text: text.clone(),
            };
            return glyph("badge", color.clone(), Some(label));
        }
    }
    if let Some((id, color)) = lang.filter(|(id, _)| id == "html") {
        debug_assert_eq!(id, "html");
        return glyph("html", if minimal { ink } else { color.clone() }, None);
    }
    let text = |style| {
        (!label.is_empty()).then(|| Label {
            style,
            text: label.clone(),
        })
    };
    if minimal {
        return Glyph {
            pack,
            file: ("minimal", if large { "file" } else { "file-small" }),
            color: ink,
            shadow: false,
            label: if large {
                text(LabelStyle::Minimal)
            } else {
                None
            },
        };
    }
    let category = file_types::icon_category(name, false);
    let (kind, color) = match category {
        IconCategory::Image => ("image", tinted(c.image)),
        IconCategory::Archive => ("archive", tinted(c.archive)),
        _ if lang.is_some() => (
            "lang",
            lang.map(|(_, color)| color.clone()).unwrap_or_default(),
        ),
        IconCategory::Code => ("code", tinted(c.code)),
        IconCategory::Media => ("media", tinted(c.media)),
        IconCategory::Executable => ("executable", tinted(c.executable)),
        _ => ("document", tinted(c.document)),
    };
    if !large {
        return match kind {
            "lang" => glyph("lang-small", color, text(LabelStyle::LangSmall)),
            "document" if !label.is_empty() && label.chars().count() <= 4 => glyph(
                "document-label-small",
                color,
                text(LabelStyle::DocumentSmall),
            ),
            "image" => glyph("image-small", color, None),
            "archive" => glyph("archive-small", color, None),
            "code" => glyph("code-small", color, None),
            "media" => glyph("media-small", color, None),
            "executable" => glyph("executable-small", color, None),
            _ => glyph("document-small", color, None),
        };
    }
    match kind {
        "lang" => glyph("lang", color, text(LabelStyle::Lang)),
        "code" if !label.is_empty() => glyph("code-label", color, text(LabelStyle::Code)),
        "document" if !label.is_empty() => {
            glyph("document-label", color, text(LabelStyle::Document))
        }
        _ => glyph(kind, color, None),
    }
}

/// `fs` (`extFontSize`): 12, 10, 8.5 or 7 for labels of up to 2, 3, 4 or
/// more characters.
fn label_font(text: &str) -> f32 {
    match text.chars().count() {
        0..=2 => 12.0,
        3 => 10.0,
        4 => 8.5,
        _ => 7.0,
    }
}

impl Label {
    /// The `<text>` element in `fill` (`currentColor`'s value).
    fn svg(&self, fill: &str) -> String {
        const SYSTEM: &str = "system-ui, sans-serif";
        const SYSTEM_APPLE: &str = "system-ui, -apple-system, sans-serif";
        let fs = label_font(&self.text);
        let (x, y, anchor, family, size, weight, opacity, spacing, ink) = match &self.style {
            LabelStyle::Badge { ink } => (
                40.0,
                38.0,
                "end",
                "Arial, sans-serif",
                25.0,
                700,
                1.0,
                -1.3,
                ink.as_str(),
            ),
            LabelStyle::LangSmall => (8.0, 12.0, "middle", SYSTEM, 7.0, 700, 1.0, 0.0, fill),
            LabelStyle::DocumentSmall => (
                9.5,
                13.5,
                "middle",
                SYSTEM,
                if self.text.chars().count() <= 2 {
                    6.5
                } else {
                    5.5
                },
                700,
                0.7,
                0.0,
                fill,
            ),
            LabelStyle::Lang => (24.0, 30.0, "middle", SYSTEM, fs + 4.0, 700, 0.8, 0.0, fill),
            LabelStyle::Code => (24.0, 33.0, "middle", SYSTEM_APPLE, fs, 700, 0.85, 0.0, fill),
            LabelStyle::Document => (24.0, 35.0, "middle", SYSTEM_APPLE, fs, 700, 0.7, 0.0, fill),
            LabelStyle::Minimal => (24.0, 35.0, "middle", SYSTEM_APPLE, fs, 600, 0.6, 0.0, fill),
        };
        format!(
            r#"<text x="{x}" y="{y}" text-anchor="{anchor}" font-family="{family}" font-size="{size}" font-weight="{weight}" letter-spacing="{spacing}" fill="{ink}" fill-opacity="{opacity}">{}</text>"#,
            xml_escape(&self.text)
        )
    }

    /// Whether the baked shadow copies it (the large art's labels do; the
    /// badge's letters do not).
    fn in_shadow(&self) -> bool {
        matches!(
            self.style,
            LabelStyle::Lang | LabelStyle::Code | LabelStyle::Document
        )
    }
}

impl Glyph {
    fn svg(&self) -> Option<String> {
        let (view, attrs, body) = svg_parts(artwork(self.file)?)?;
        let paint = |color: &str, paper: &str| {
            resolve_css_vars_with(&format!("<g{attrs}>{body}</g>"), &|name| {
                (name == "--icon-paper").then(|| paper.to_string())
            })
            .replace("currentColor", color)
        };
        let mut svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{view}" height="{view}" viewBox="0 0 {view} {view}" fill="none">"#
        );
        if self.shadow {
            // 2 CSS px at 64px: 1.5 units of 48, 0.75 of 24, 4 of 128; the
            // paper takes the ink (`--icon-paper: currentColor`).
            svg.push_str(&format!(
                r#"<g transform="translate(0 {})" opacity="0.2">{}"#,
                view / 32.0,
                paint("#000", "#000")
            ));
            if let Some(label) = self.label.as_ref().filter(|l| l.in_shadow()) {
                svg.push_str(&label.svg("#000"));
            }
            svg.push_str("</g>");
        }
        svg.push_str(&paint(&self.color, "white"));
        if let Some(label) = &self.label {
            svg.push_str(&label.svg(&self.color));
        }
        svg.push_str("</svg>");
        Some(svg)
    }
}

impl Catppuccin {
    fn svg(&self) -> Option<String> {
        let (_, attrs, body) = svg_parts(artwork(("catppuccin", self.id))?)?;
        let mut svg = String::from(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none">"#,
        );
        svg.push_str(&paint_catppuccin(
            &format!("<g{attrs}>{body}</g>"),
            self.light,
            self.tint.as_deref(),
            self.folder.as_deref(),
        ));
        if let Some((kind, surface, file_tint)) = &self.badge {
            let b = special_folders::catppuccin_badge_box(self.large);
            let outline = self
                .folder
                .clone()
                .or_else(|| file_tint.clone())
                .or_else(|| catppuccin_color("text", self.light))?;
            let glyph = catppuccin_folder_glyph(artwork(("catppuccin", kind.catppuccin_id()))?)?;
            let (_, gattrs, gbody) = svg_parts(&glyph)?;
            // The badge recomputes the palette with `--icon-pack-tint` set
            // to the file tint, so the glyph keeps its accent (#1491).
            let glyph = paint_catppuccin(
                &format!("<g{gattrs}>{gbody}</g>"),
                self.light,
                file_tint.as_deref(),
                self.folder.as_deref(),
            );
            // `CATPPUCCIN_GLYPH_CROP`: the 9-unit square at (7, 8).
            svg.push_str(&format!(
                r#"<g class="special-folder-badge"><rect x="{}" y="{}" width="{w}" height="{w}" rx="{}" fill="{surface}" stroke="{outline}" stroke-width="{}"/><g stroke-width="{}" transform="translate({} {}) scale({}) translate(-7 -8)">{glyph}</g></g>"#,
                b.x,
                b.y,
                b.rx,
                b.ring,
                if self.large { 1.0 } else { 1.4 },
                b.glyph_x,
                b.glyph_y,
                b.glyph_w / 9.0,
                w = b.w,
            ));
        }
        // The 48-unit decoration overlay on the 16-unit sprite.
        match self.decoration {
            FolderDecoration::None => {}
            FolderDecoration::Linked => svg.push_str(&format!(
                r#"<g transform="scale({s})"><path d="M18 34L30 22M30 22H21M30 22V31" stroke="{}" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/></g>"#,
                self.link,
                s = 1.0 / 3.0,
            )),
            FolderDecoration::Repository => svg.push_str(&format!(
                r#"<g transform="scale({s})">{}</g>"#,
                RepositoryGlyph::catppuccin(self.large).svg(&self.git),
                s = 1.0 / 3.0,
            )),
        }
        svg.push_str("</svg>");
        Some(svg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::theme::{tokens, Rgba};

    fn parse(svg: &str) {
        usvg::Tree::from_str(svg, &usvg::Options::default())
            .unwrap_or_else(|e| panic!("{e}: {svg}"));
    }

    fn glyph(pack: IconPack, name: &str, large: bool) -> Glyph {
        glyph_in(&tokens(false), pack, name, large)
    }

    fn glyph_in(t: &ThemeTokens, pack: IconPack, name: &str, large: bool) -> Glyph {
        match EntryArt::of(pack, t, name, false, FolderDecoration::None, large) {
            EntryArt::Glyph(g) => g,
            other => panic!("{name}: {other:?}"),
        }
    }

    #[test]
    fn follow_color_theme_resolves_the_suggestion() {
        assert_eq!(
            resolve_icon_theme("classic", "'minimal'"),
            IconPack::Classic
        );
        assert_eq!(
            resolve_icon_theme("default", "'minimal'"),
            IconPack::Minimal
        );
        assert_eq!(
            resolve_icon_theme("default", " \"catppuccin\" "),
            IconPack::Catppuccin
        );
        assert_eq!(
            resolve_icon_theme("default", "'default'"),
            IconPack::Classic
        );
        assert_eq!(resolve_icon_theme("default", ""), IconPack::Material);
        assert_eq!(
            resolve_icon_theme("default", "'nonsense'"),
            IconPack::Material
        );
        // A value no pack names follows the theme like `default`.
        assert_eq!(resolve_icon_theme("bogus", "'minimal'"), IconPack::Minimal);
        assert_eq!(
            resolve_icon_theme("", &"'".repeat(10_000)),
            IconPack::Material
        );
    }

    /// `FileIcon.svelte`'s dispatch order for Classic: video, brand,
    /// badge, html, then the category art (`lang` for a listed language
    /// without its own glyph).
    #[test]
    fn classic_dispatch_follows_the_webview_order() {
        let cases = [
            ("clip.mkv", ("classic", "video-small")),
            ("main.py", ("classic", "python")),
            ("site.css", ("classic", "css")),
            ("app.ts", ("classic", "badge")),
            ("index.HTM", ("classic", "html")),
            ("main.rs", ("classic", "lang-small")),
            ("photo.png", ("classic", "image-small")),
            ("a.zip", ("classic", "archive-small")),
            ("song.mp3", ("classic", "media-small")),
            ("run.exe", ("classic", "executable-small")),
            ("notes.txt", ("classic", "document-label-small")),
            ("data.longext", ("classic", "document-small")),
            ("README", ("classic", "document-small")),
            ("x.yaml", ("classic", "code-small")),
        ];
        for (name, file) in cases {
            let g = glyph(IconPack::Classic, name, false);
            let want = if file.1 == "video-small" {
                ("classic", "video")
            } else {
                file
            };
            assert_eq!(g.file, want, "{name}");
            assert!(!g.shadow, "16px draws no shadow: {name}");
        }
        let big = |n| glyph(IconPack::Classic, n, true);
        assert_eq!(big("x.yaml").file, ("classic", "code-label"));
        assert_eq!(big("notes.txt").file, ("classic", "document-label"));
        assert_eq!(big("README").file, ("classic", "document"));
        assert_eq!(big("main.rs").file, ("classic", "lang"));
        assert_eq!(big("photo.png").file, ("classic", "image"));
        assert!(big("photo.png").shadow);
    }

    #[test]
    fn minimal_draws_monochrome_outlines_except_brands() {
        let t = tokens(false);
        for name in ["main.py", "app.ts", "notes.txt", "a.zip"] {
            let g = glyph(IconPack::Minimal, name, false);
            assert_eq!(g.file, ("minimal", "file-small"), "{name}");
            assert_eq!(g.color, rgb(t.text_secondary), "{name}");
        }
        let large = glyph(IconPack::Minimal, "a.zip", true);
        assert_eq!(large.file, ("minimal", "file"));
        assert!(!large.shadow);
        assert_eq!(large.label.unwrap().text, "ZIP");
        // Video and html keep their glyph, in the Minimal ink.
        assert_eq!(
            glyph(IconPack::Minimal, "a.mp4", false).file,
            ("classic", "video")
        );
        assert_eq!(
            glyph(IconPack::Minimal, "a.html", false).file,
            ("classic", "html")
        );
    }

    #[test]
    fn the_theme_tint_wins_where_the_webview_reads_it() {
        let mut t = tokens(true);
        t.icons.file_tint = Some(Rgba::hex(0x00cc33));
        assert_eq!(
            glyph_in(&t, IconPack::Classic, "a.zip", false).color,
            "#00cc33"
        );
        // Without the tint a category colour, else the row's own colour.
        let mut u = tokens(true);
        u.icons.archive = Some(Rgba::hex(0xd65d0e));
        let g = |t: &ThemeTokens, n| match EntryArt::of(
            IconPack::Classic,
            t,
            n,
            false,
            FolderDecoration::None,
            false,
        ) {
            EntryArt::Glyph(g) => g.color,
            _ => unreachable!(),
        };
        assert_eq!(g(&u, "a.zip"), "#d65d0e");
        assert_eq!(g(&tokens(true), "a.pdf"), "#d13438");
        // Language colours are the language's own.
        assert_eq!(g(&t, "main.rs"), "#dea584");
        let m = EntryArt::of(
            IconPack::Material,
            &t,
            "a.zip",
            false,
            FolderDecoration::None,
            false,
        );
        assert!(
            m.svg().unwrap().contains("#00cc33"),
            "Material takes the tint"
        );
    }

    #[test]
    fn labels_and_shadows_compose_as_the_webview_draws_them() {
        let badge = glyph(IconPack::Classic, "app.ts", true).svg().unwrap();
        assert!(badge.contains(r##">TS</text>"##) && badge.contains(r##"fill="#fff""##));
        assert!(badge.contains(r#"opacity="0.2""#), "baked shadow");
        assert_eq!(
            badge.matches("<text").count(),
            1,
            "badge letters cast no shadow"
        );
        let code = glyph(IconPack::Classic, "x.yaml", true).svg().unwrap();
        assert_eq!(
            code.matches(">YAML</text>").count(),
            2,
            "label in shadow and on top"
        );
        assert!(code.contains(r#"font-size="8.5""#), "four letters take 8.5");
        let small = glyph(IconPack::Classic, "notes.txt", false).svg().unwrap();
        assert!(small.contains(r#"font-size="5.5""#) && !small.contains("opacity=\"0.2\""));
        // A hostile extension is escaped, not parsed as markup.
        let hostile = glyph(IconPack::Classic, "x.<a&", true).svg().unwrap();
        assert!(hostile.contains("&lt;A&amp;"), "{hostile}");
        parse(&hostile);
    }

    #[test]
    fn every_pack_entry_parses() {
        let names = [
            "a.ts", "a.js", "a.py", "a.css", "a.html", "a.rs", "a.png", "a.zip", "a.mp3", "a.mkv",
            "a.exe", "a.txt", "a.pdf", "a.bin", "README", "a.vue", "", ".",
        ];
        for t in [tokens(true), tokens(false)] {
            for pack in [
                IconPack::Material,
                IconPack::Classic,
                IconPack::Minimal,
                IconPack::Catppuccin,
            ] {
                for large in [false, true] {
                    for name in names {
                        let art =
                            EntryArt::of(pack, &t, name, false, FolderDecoration::None, large);
                        let svg = art.svg().unwrap_or_else(|| panic!("{pack:?} {name}"));
                        assert!(!svg.contains("var("), "{pack:?} {name}: {svg}");
                        assert!(!svg.contains("currentColor"), "{pack:?} {name}");
                        parse(&svg);
                    }
                    for (name, deco) in [
                        ("plain", FolderDecoration::None),
                        ("src", FolderDecoration::None),
                        ("gdrive", FolderDecoration::None),
                        ("link", FolderDecoration::Linked),
                        ("repo", FolderDecoration::Repository),
                    ] {
                        let svg = EntryArt::of(pack, &t, name, true, deco, large)
                            .svg()
                            .unwrap();
                        assert!(
                            !svg.contains("var(") && !svg.contains("currentColor"),
                            "{pack:?} {name}: {svg}"
                        );
                        parse(&svg);
                    }
                }
            }
        }
    }

    #[test]
    fn every_language_brand_has_its_artwork() {
        let langs = languages();
        assert!(langs.languages.len() >= 20);
        for brand in &langs.brands {
            let file = BRAND_FILES.iter().find(|f| *f == brand);
            assert!(
                file.is_some_and(|f| artwork(("classic", f)).is_some()),
                "{brand}"
            );
        }
        for id in super::super::IDENTITIES {
            assert!(artwork(("catppuccin", id)).is_some(), "{id}");
        }
    }

    #[test]
    fn catppuccin_paints_its_palette_by_scheme_and_tint() {
        let dark = EntryArt::of(
            IconPack::Catppuccin,
            &tokens(true),
            "a.ts",
            false,
            FolderDecoration::None,
            false,
        );
        let light = EntryArt::of(
            IconPack::Catppuccin,
            &tokens(false),
            "a.ts",
            false,
            FolderDecoration::None,
            false,
        );
        assert!(dark.svg().unwrap().contains("#89b4fa"), "Mocha blue");
        assert!(light.svg().unwrap().contains("#1e66f5"), "Latte blue");
        let mut t = tokens(true);
        t.icons.code = Some(Rgba::hex(0x83a598));
        let tinted = EntryArt::of(
            IconPack::Catppuccin,
            &t,
            "a.ts",
            false,
            FolderDecoration::None,
            false,
        );
        let svg = tinted.svg().unwrap();
        assert!(svg.contains("#83a598") && !svg.contains("#89b4fa"), "{svg}");
        // A folder's outline is the folder colour, a repository's Git's.
        let folder = EntryArt::of(
            IconPack::Catppuccin,
            &t,
            "plain",
            true,
            FolderDecoration::None,
            false,
        );
        assert!(folder.svg().unwrap().contains(&rgb(t.folder)));
        let repo = EntryArt::of(
            IconPack::Catppuccin,
            &t,
            "r",
            true,
            FolderDecoration::Repository,
            false,
        );
        let svg = repo.svg().unwrap();
        assert!(svg.contains(&rgb(t.git_badge)) && svg.contains("<circle"));
    }

    /// `special-folder-icons.spec`: a link or repository keeps its emblem
    /// and takes no badge in any pack; an ordinary folder takes none.
    #[test]
    fn only_plain_special_folders_take_a_badge() {
        let t = tokens(true);
        for pack in [
            IconPack::Material,
            IconPack::Classic,
            IconPack::Minimal,
            IconPack::Catppuccin,
        ] {
            let svg = |name, deco| {
                EntryArt::of(pack, &t, name, true, deco, false)
                    .svg()
                    .unwrap()
            };
            let badged = |svg: &str| svg.contains("special-folder-badge") || svg.contains("<rect");
            assert!(badged(&svg("src", FolderDecoration::None)), "{pack:?}");
            assert!(!badged(&svg("plain", FolderDecoration::None)), "{pack:?}");
            for deco in [FolderDecoration::Linked, FolderDecoration::Repository] {
                assert!(!badged(&svg("src", deco)), "{pack:?} {deco:?}");
            }
            assert!(
                svg("src", FolderDecoration::Repository).contains("git-repo-emblem"),
                "{pack:?}"
            );
        }
    }

    #[test]
    fn catppuccin_special_folder_glyphs_drop_only_the_outline() {
        for (kind, _, _) in special_folders::KINDS {
            let art = artwork(("catppuccin", kind.catppuccin_id())).unwrap();
            let glyph = catppuccin_folder_glyph(art).unwrap_or_else(|| panic!("{kind:?}"));
            assert_eq!(
                art.matches("<path").count() - 1,
                glyph.matches("<path").count(),
                "{kind:?}"
            );
            assert!(
                !glyph.contains("M 4.5,4.5") && !glyph.contains("M4.5 4.5"),
                "{kind:?}"
            );
        }
        assert_eq!(
            catppuccin_folder_glyph("<svg><path d=\"M1 1\"/></svg>"),
            None
        );
        let src = EntryArt::of(
            IconPack::Catppuccin,
            &tokens(true),
            "src",
            true,
            FolderDecoration::None,
            false,
        );
        let svg = src.svg().unwrap();
        assert!(
            svg.contains("special-folder-badge") && svg.contains("#a6e3a1"),
            "glyph keeps its green"
        );
    }
}

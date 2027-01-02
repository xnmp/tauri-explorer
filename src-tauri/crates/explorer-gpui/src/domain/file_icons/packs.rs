//! The icon packs (`FileIcon.svelte`, `FolderIcon.svelte`,
//! `MaterialFileIcon.svelte`, `CatppuccinFileIcon.svelte`,
//! `icons/LargeFileArt.svelte`, `domain/icon-themes.ts`): which pack draws,
//! which shared artwork file an entry takes in it, and the SVG composed from
//! that file with the theme's paint, text labels and baked shadow. The
//! artwork is the WebView's own per-glyph files under
//! `components/icons/{material,classic,minimal,catppuccin}/`, read at build
//! time, never copied.

use super::{
    extension_label, file_identity, folder_svg, in_palette, material_svg, resolve_css_vars_with,
    rgb, symbol_entry, xml_escape, FolderDecoration, RepositoryGlyph, Sprite, Symbol,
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
    Pixel,
}

impl IconPack {
    pub fn id(self) -> &'static str {
        match self {
            IconPack::Material => "material",
            IconPack::Classic => "classic",
            IconPack::Minimal => "minimal",
            IconPack::Catppuccin => "catppuccin",
            IconPack::Pixel => "pixel",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Some(match id {
            "material" => IconPack::Material,
            "classic" => IconPack::Classic,
            "minimal" => IconPack::Minimal,
            "catppuccin" => IconPack::Catppuccin,
            "pixel" => IconPack::Pixel,
            _ => return None,
        })
    }

    /// Whether the pack draws folders as outlines (`outlinedFolder`, the
    /// photo folder's `.outlined-folder`).
    pub fn outlines_folders(self) -> bool {
        matches!(self, IconPack::Minimal | IconPack::Catppuccin)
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
    ("pixel", "Pixel", "16-color pixel art, like a 90s desktop"),
    (
        "default",
        "Follow Color Theme",
        "Use the color theme\u{2019}s suggested icons; Material otherwise",
    ),
];

/// The pack drawn for the `iconTheme` choice (`resolveIconTheme`): a pack
/// is itself; `default` (or a value no pack names) follows the colour
/// theme's suggestion ([`suggested_pack`]).
pub fn pack_for(choice: &str, suggestion: IconPack) -> IconPack {
    IconPack::parse(choice).unwrap_or(suggestion)
}

/// A colour theme's `--theme-icon-pack` as a pack: its legacy `default`
/// meant the original Classic family, and anything no pack names is
/// Material.
pub fn suggested_pack(raw: &str) -> IconPack {
    let id = raw.trim();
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
    /// `--icon-<category>`, in [`TINTED`]'s order.
    pub categories: [Option<Rgba>; 6],
    /// `--icon-link-arrow`: a linked folder's arrow, over each pack's own
    /// fallback.
    pub link_arrow: Option<Rgba>,
    pub suggestion: IconPack,
}

/// The categories a theme may colour, with their variable's name.
pub const TINTED: [(IconCategory, &str); 6] = [
    (IconCategory::Image, "icon-image"),
    (IconCategory::Archive, "icon-archive"),
    (IconCategory::Code, "icon-code"),
    (IconCategory::Media, "icon-media"),
    (IconCategory::Executable, "icon-executable"),
    (IconCategory::Document, "icon-document"),
];

impl IconColors {
    /// A theme that sets none of them (the bundled light and dark).
    pub const UNSET: IconColors = IconColors {
        file_tint: None,
        categories: [None; 6],
        link_arrow: None,
        suggestion: IconPack::Material,
    };

    /// `var(--icon-<category>)`.
    pub fn category(&self, category: IconCategory) -> Option<Rgba> {
        let i = TINTED.iter().position(|(c, _)| *c == category)?;
        self.categories[i]
    }

    /// `var(--icon-file-tint, var(--icon-<category>))` for a Material or
    /// Catppuccin identity (`CATEGORIES`, `file-icon-identity.ts`): a
    /// folder takes the folder colour; unset when both are.
    fn tint(&self, identity: &str, folder: Rgba) -> Option<Rgba> {
        let category = match identity {
            "folder" => return self.file_tint.or(Some(folder)),
            "markdown" | "pdf" | "word" | "spreadsheet" | "presentation" | "database" | "font"
            | "shortcut" | "text" | "file" | "file-label" => IconCategory::Document,
            "image" => IconCategory::Image,
            "archive" => IconCategory::Archive,
            "audio" | "video" => IconCategory::Media,
            "executable" => IconCategory::Executable,
            _ => IconCategory::Code,
        };
        self.file_tint.or(self.category(category))
    }
}

/// What an entry draws in a pack, with every colour resolved: cheap to
/// build per row, and its `Debug` form names everything that changes its
/// pixels, so it keys the rasterised-icon cache. [`EntryArt::svg`] composes
/// the SVG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryArt {
    /// A Material file in the theme's `--icon-pack-tint` when it sets one,
    /// else its own colours in the theme's hues.
    Material { id: &'static str, paint: Paint },
    /// One Classic or Minimal artwork file in `color`, with its text label
    /// and, at 64px, its baked shadow.
    Glyph(Glyph),
    /// The Material, Classic or Minimal folder.
    Folder(Folder),
    /// A Catppuccin file or folder.
    Catppuccin(Catppuccin),
    /// A Pixel file or folder.
    Pixel(super::pixel::Pixel),
}

/// What colours a Material file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    One(Rgba),
    Hues([Rgba; 5]),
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
    /// The decoration's colour: the repository glyph's ink (the
    /// knocked-out background on a filled folder, the Git colour on an
    /// outline one), or the link arrow's (`--icon-link-arrow`, else white
    /// on a filled folder and the folder's own colour on an outline).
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

/// An artwork's symbol in its pack's sprite, and the id as the sprite
/// spells it (a runtime name such as `code-small` resolved to the sprite's
/// own `'static` key).
pub fn artwork((dir, name): (&str, &str)) -> Option<(&'static str, &'static Symbol)> {
    let sprite = match dir {
        "classic" => Sprite::Classic,
        "minimal" => Sprite::Minimal,
        "catppuccin" => Sprite::Catppuccin,
        _ => return None,
    };
    symbol_entry(sprite, name)
}

/// Catppuccin palette colours (`--ctp-<name>` from `CatppuccinFileIcon.svelte`):
/// Mocha (dark) and Latte (light).
const CATPPUCCIN_PALETTE: &[(&str, &str, &str)] = &[
    ("blue", "#89b4fa", "#1e66f5"),
    ("sapphire", "#74c7ec", "#209fb5"),
    ("sky", "#89dceb", "#04a5e5"),
    ("red", "#f38ba8", "#d20f39"),
    ("peach", "#fab387", "#fe640b"),
    ("yellow", "#f9e2af", "#df8e1d"),
    ("green", "#a6e3a1", "#40a02b"),
    ("mauve", "#cba6f7", "#8839ef"),
    ("pink", "#f5c2e7", "#ea76cb"),
    ("text", "#cdd6f4", "#4c4f69"),
    ("flamingo", "#f2cdcd", "#dd7878"),
    ("maroon", "#eba0ac", "#e64553"),
    ("teal", "#94e2d5", "#179299"),
    ("overlay1", "#7f849c", "#8c8fa1"),
];

pub fn catppuccin_color(name: &str, light: bool) -> Option<String> {
    CATPPUCCIN_PALETTE
        .iter()
        .find(|(k, _, _)| *k == name)
        .map(|(_, dark, l)| if light { *l } else { *dark }.to_string())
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
            IconPack::Pixel => {
                EntryArt::Pixel(super::pixel::Pixel::of(t, name, is_dir, decoration))
            }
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
                    tint: c.tint(id, t.folder).map(rgb),
                    folder: folder.map(rgb),
                    decoration,
                    badge: special.map(|kind| (kind, rgb(t.background), c.file_tint.map(rgb))),
                    link: rgb(c.link_arrow.unwrap_or(t.folder)),
                    git: rgb(t.git_badge),
                })
            }
            _ if is_dir => {
                let (fill, ink) = match (decoration, pack) {
                    (FolderDecoration::Repository, IconPack::Minimal) => (t.git_badge, t.git_badge),
                    (FolderDecoration::Repository, _) => (t.git_badge, t.git_badge_glyph),
                    (FolderDecoration::Linked, _) => (
                        t.folder,
                        c.link_arrow.unwrap_or(if pack == IconPack::Minimal {
                            t.folder
                        } else {
                            Rgba(255, 255, 255, 255)
                        }),
                    ),
                    _ => (t.folder, t.background),
                };
                let badge = special.map(|kind| {
                    let paint = if pack == IconPack::Minimal {
                        special_folders::BadgePaint::minimal(large, rgb(fill), rgb(t.background))
                    } else {
                        special_folders::BadgePaint::tinted(
                            kind,
                            large,
                            t,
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
                let paint =
                    (c.tint(id, t.folder)).map_or(Paint::Hues(t.icon_palette()), Paint::One);
                EntryArt::Material { id, paint }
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
            EntryArt::Material { id, paint } => {
                let svg = material_svg(id)?;
                Some(match paint {
                    Paint::One(tint) => resolve_css_vars_with(&svg, &|name| {
                        (name == "--icon-pack-tint").then(|| rgb(*tint))
                    }),
                    Paint::Hues(palette) => in_palette(&super::resolve_css_vars(&svg), palette),
                })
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
            EntryArt::Pixel(p) => p.svg(),
        }
    }

    /// The pack that drew it (`data-icon-theme`).
    pub fn pack(&self) -> IconPack {
        match self {
            EntryArt::Material { .. } => IconPack::Material,
            EntryArt::Glyph(g) => g.pack,
            EntryArt::Folder(f) => f.pack,
            EntryArt::Catppuccin(_) => IconPack::Catppuccin,
            EntryArt::Pixel(_) => IconPack::Pixel,
        }
    }

    /// Whether this is the web-document glyph (`.icon-html`, #821).
    pub fn is_html(&self) -> bool {
        match self {
            EntryArt::Material { id, .. } | EntryArt::Catppuccin(Catppuccin { id, .. }) => {
                *id == "html"
            }
            EntryArt::Glyph(g) => g.file == ("classic", "html"),
            EntryArt::Pixel(p) => p.picture == super::pixel::Picture::Web,
            EntryArt::Folder(_) => false,
        }
    }
}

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
    let themed = |color: &str| {
        Rgba::parse(color).map_or_else(String::new, |own| rgb(own.in_palette(&t.icon_palette())))
    };
    let tinted = |own: Option<Rgba>| {
        c.file_tint
            .or(own)
            .map(rgb)
            .or_else(|| file_types::icon_color(name, false).map(themed))
            .unwrap_or_default()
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
        return glyph(
            "video",
            if minimal {
                ink
            } else {
                tinted(c.category(IconCategory::Media))
            },
            None,
        );
    }
    if let Some((id, color)) = lang.filter(|_| !minimal) {
        if langs.brands.contains(id) {
            if let Some((file, _)) = artwork(("classic", id)) {
                return glyph(file, themed(color), None);
            }
        }
        if let Some((text, ink)) = langs.badges.get(id) {
            let label = Label {
                style: LabelStyle::Badge { ink: ink.clone() },
                text: text.clone(),
            };
            return glyph("badge", themed(color), Some(label));
        }
    }
    if let Some((_, color)) = lang.filter(|(id, _)| id == "html") {
        return glyph("html", if minimal { ink } else { themed(color) }, None);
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
        IconCategory::Image => ("image", tinted(c.category(IconCategory::Image))),
        IconCategory::Archive => ("archive", tinted(c.category(IconCategory::Archive))),
        _ if lang.is_some() => (
            "lang",
            lang.map(|(_, color)| themed(color)).unwrap_or_default(),
        ),
        IconCategory::Code => ("code", tinted(c.category(IconCategory::Code))),
        IconCategory::Media => ("media", tinted(c.category(IconCategory::Media))),
        IconCategory::Executable => ("executable", tinted(c.category(IconCategory::Executable))),
        _ => ("document", tinted(c.category(IconCategory::Document))),
    };
    // `FileIcon.svelte`: `${docLabel ? "document-label" : kind}-small`;
    // `LargeFileArt.svelte`: `${kind}-label` for a labelled code or
    // document file.
    let doc_label = kind == "document" && !label.is_empty() && label.encode_utf16().count() <= 4;
    let (file, style) = match (large, kind) {
        (false, "lang") => ("lang-small".to_string(), Some(LabelStyle::LangSmall)),
        (false, _) if doc_label => (
            "document-label-small".to_string(),
            Some(LabelStyle::DocumentSmall),
        ),
        (false, _) => (format!("{kind}-small"), None),
        (true, "lang") => (kind.to_string(), Some(LabelStyle::Lang)),
        (true, "code" | "document") if !label.is_empty() => (
            format!("{kind}-label"),
            Some(if kind == "code" {
                LabelStyle::Code
            } else {
                LabelStyle::Document
            }),
        ),
        (true, _) => (kind.to_string(), None),
    };
    let file = artwork(("classic", &file)).map_or(kind, |(file, _)| file);
    glyph(file, color, style.and_then(text))
}

/// `fs` (`extFontSize`): 12, 10, 8.5 or 7 for labels of up to 2, 3, 4 or
/// more characters.
fn label_font(text: &str) -> f32 {
    match text.encode_utf16().count() {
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
        let (_, (view, attrs, body)) = artwork(self.file)?;
        let view = *view;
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
        let (_, (_, attrs, body)) = artwork(("catppuccin", self.id))?;
        self.drawn(&format!("<g{attrs}>{body}</g>"))
    }

    /// `art` in this entry's colours, with what a folder carries on it.
    pub(super) fn drawn(&self, art: &str) -> Option<String> {
        let mut svg = String::from(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none">"#,
        );
        svg.push_str(&paint_catppuccin(
            art,
            self.light,
            self.tint.as_deref(),
            self.folder.as_deref(),
        ));
        if let Some((kind, surface, file_tint)) = &self.badge {
            let b = special_folders::catppuccin_badge_box(self.large);
            // A folder always has its outline colour.
            let outline = self.folder.as_deref()?;
            // The sprite's `folder-<kind>-glyph`: the art without the shared
            // folder outline (`catppuccinFolderGlyph`).
            let (_, (_, gattrs, gbody)) =
                artwork(("catppuccin", &format!("folder-{}-glyph", kind.id())))?;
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

    /// #2711: on a theme of one hue no file keeps a colour of another, its
    /// white marks stay, and a colour the theme names still wins.
    #[test]
    fn files_take_the_hues_of_the_colour_theme() {
        let red = "[data-theme=\"reds\"] { color-scheme: dark; --theme-name: \"Reds\"; --accent: #da7a6f; --icon-folder: #ecbeb9; \
                   --system-critical: #9b584d; --system-success: #9f6769; --system-caution: #bb6d6c; }";
        let themes = crate::domain::theme::ThemeCatalog::new(&[("reds.css".into(), red.into())]);
        let mut t = themes.tokens("reds", true);
        let none = FolderDecoration::None;
        for pack in [IconPack::Material, IconPack::Classic] {
            for name in ["a.md", "a.ts", "a.py", "a.png", "a.xlsx"] {
                let art = |t: &ThemeTokens| {
                    EntryArt::of(pack, t, name, false, none, true)
                        .svg()
                        .unwrap()
                };
                let colors = |svg: String| -> Vec<Rgba> {
                    (svg.match_indices('#'))
                        .filter_map(|(i, _)| Rgba::parse(svg.get(i..i + 7)?))
                        .filter(|c| c.0.abs_diff(c.1).max(c.1.abs_diff(c.2)) > 24)
                        .collect()
                };
                let drawn = colors(art(&t));
                assert!(
                    drawn.iter().all(|c| c.0 > c.1 && c.0 > c.2),
                    "{pack:?} {name}: {drawn:?}"
                );
                let light = colors(art(&themes.tokens("light", false)));
                assert!(!drawn.is_empty() && drawn != light, "{pack:?} {name}");
            }
        }
        t.icons.file_tint = Some(Rgba::hex(0x00cc33));
        let svg = EntryArt::of(IconPack::Material, &t, "a.md", false, none, true).svg();
        let svg = svg.unwrap();
        assert!(svg.contains("#00cc33") && svg.contains("#fff"), "{svg}");
    }

    #[test]
    fn follow_color_theme_resolves_the_suggestion() {
        let resolve = |choice: &str, raw: &str| pack_for(choice, suggested_pack(raw));
        assert_eq!(resolve("classic", "'minimal'"), IconPack::Classic);
        assert_eq!(resolve("default", "'minimal'"), IconPack::Minimal);
        assert_eq!(resolve("default", " \"catppuccin\" "), IconPack::Catppuccin);
        assert_eq!(resolve("default", "'default'"), IconPack::Classic);
        assert_eq!(resolve("default", ""), IconPack::Material);
        assert_eq!(resolve("default", "'nonsense'"), IconPack::Material);
        // A value no pack names follows the theme like `default`.
        assert_eq!(resolve("bogus", "'minimal'"), IconPack::Minimal);
        assert_eq!(resolve("", &"'".repeat(10_000)), IconPack::Material);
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
        u.icons.categories[1] = Some(Rgba::hex(0xd65d0e));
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
        let dark = tokens(true);
        let own = Rgba::hex(0xd13438).in_palette(&dark.icon_palette());
        assert_eq!(g(&dark, "a.pdf"), rgb(own));
        // So are language colours.
        let rust = Rgba::hex(0xdea584).in_palette(&t.icon_palette());
        assert_eq!(g(&t, "main.rs"), rgb(rust));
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

    /// `--icon-link-arrow` colours a linked folder's arrow in every pack;
    /// unset, Material and Classic draw it white and Minimal and Catppuccin
    /// in the folder colour (`var(--icon-link-arrow, …)`).
    #[test]
    fn the_link_arrow_follows_icon_link_arrow() {
        let arrow = |t: &ThemeTokens, pack, large| {
            let svg = EntryArt::of(pack, t, "x", true, FolderDecoration::Linked, large)
                .svg()
                .unwrap();
            let at = svg
                .find("M18 34L30 22")
                .or_else(|| svg.find("M7 12L11 8"))
                .unwrap();
            let stroke = &svg[at..][svg[at..].find("stroke=\"").unwrap() + 8..];
            stroke[..7].to_string()
        };
        let mut t = tokens(false);
        let folder = rgb(t.folder);
        for large in [false, true] {
            assert_eq!(arrow(&t, IconPack::Material, large), "#ffffff");
            assert_eq!(arrow(&t, IconPack::Classic, large), "#ffffff");
            assert_eq!(arrow(&t, IconPack::Minimal, large), folder);
            assert_eq!(arrow(&t, IconPack::Catppuccin, large), folder);
        }
        t.icons.link_arrow = Some(Rgba::hex(0x123456));
        for pack in [
            IconPack::Material,
            IconPack::Classic,
            IconPack::Minimal,
            IconPack::Catppuccin,
        ] {
            for large in [false, true] {
                assert_eq!(arrow(&t, pack, large), "#123456", "{pack:?} {large}");
            }
        }
    }

    /// Every symbol the dispatch can ask for is in its pack's sprite: each
    /// brand and identity, each Classic kind at both sizes with and without
    /// a label, and each special folder's Catppuccin glyph.
    #[test]
    fn every_artwork_the_dispatch_draws_is_in_its_sprite() {
        let langs = languages();
        assert!(langs.languages.len() >= 20);
        for brand in &langs.brands {
            assert!(artwork(("classic", brand)).is_some(), "{brand}");
        }
        for id in super::super::IDENTITIES.iter().chain(&["folder"]) {
            assert!(artwork(("catppuccin", id)).is_some(), "{id}");
        }
        for kind in [
            "image",
            "archive",
            "lang",
            "code",
            "media",
            "executable",
            "document",
        ] {
            for (large, labelled) in [(false, false), (true, false), (true, true)] {
                let name = match kind {
                    "image" => "a.png",
                    "archive" => "a.zip",
                    "lang" => "a.rs",
                    "code" => "a.yaml",
                    "media" => "a.mp3",
                    "executable" => "a.exe",
                    _ => {
                        if labelled {
                            "a.txt"
                        } else {
                            "README"
                        }
                    }
                };
                let g = glyph(IconPack::Classic, name, large);
                assert!(artwork(g.file).is_some(), "{name} {large}: {:?}", g.file);
            }
        }
        for (name, want) in [
            ("notes.txt", "document-label-small"),
            ("a.yaml", "code-small"),
        ] {
            assert_eq!(glyph(IconPack::Classic, name, false).file.1, want);
        }
        for name in ["clip.mkv", "index.html", "main.py", "app.ts"] {
            for large in [false, true] {
                assert!(
                    artwork(glyph(IconPack::Classic, name, large).file).is_some(),
                    "{name}"
                );
            }
        }
        for (kind, _, _) in special_folders::KINDS {
            let glyph = format!("folder-{}-glyph", kind.id());
            assert!(artwork(("catppuccin", &glyph)).is_some(), "{glyph}");
            assert!(
                crate::domain::file_icons::symbol(Sprite::FolderGlyphs, kind.id()).is_some(),
                "{kind:?}"
            );
        }
        assert!(artwork(("classic", "no-such-art")).is_none());
        assert!(artwork(("elsewhere", "badge")).is_none());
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
        t.icons.categories[2] = Some(Rgba::hex(0x83a598));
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

    /// A Catppuccin special folder's badge draws the sprite's glyph,
    /// without the shared folder outline, in its own accent.
    #[test]
    fn catppuccin_special_folders_badge_their_own_glyph() {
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

    /// `e2e/icon-shadow-filter.spec.ts` (RN-6): Classic 64px (Tiles) artwork
    /// bakes a static offset `#000` shadow at 0.2 opacity before the real
    /// artwork (never a CSS filter); 16px (Details/List) rows draw none, and
    /// every entry in all four packs produces valid SVG.
    #[test]
    fn tiles_bake_static_icon_shadows_and_small_rows_draw_none() {
        let light = tokens(false);
        let dark = tokens(true);
        let entries = [
            ("notes.txt", false, FolderDecoration::None),
            ("Folder", true, FolderDecoration::None),
            ("App.tsx", false, FolderDecoration::None),
            ("index.html", false, FolderDecoration::None),
            ("movie.mp4", false, FolderDecoration::None),
            ("Repository", true, FolderDecoration::Repository),
        ];
        for (name, is_dir, deco) in entries {
            let large = EntryArt::of(IconPack::Classic, &light, name, is_dir, deco, true)
                .svg()
                .expect("classic large svg");
            let shadow_pos = large
                .find(r#"opacity="0.2""#)
                .unwrap_or_else(|| panic!("{name}: missing baked shadow in {large}"));
            assert!(
                large.contains(r#"transform="translate(0 "#),
                "{name}: shadow offset"
            );
            assert!(
                !large.contains("drop-shadow") && !large.contains("feDropShadow"),
                "{name}: no filter shadow"
            );
            // The baked shadow precedes the real artwork inside the root <svg>.
            let first_g = large.find("<g ").or_else(|| large.find("<path ")).unwrap();
            assert!(
                shadow_pos < first_g + 64,
                "{name}: baked shadow drawn beneath real artwork"
            );

            let small = EntryArt::of(IconPack::Classic, &light, name, is_dir, deco, false)
                .svg()
                .expect("classic small svg");
            assert!(
                !small.contains(r#"opacity="0.2""#),
                "{name}: 16px row draws no baked shadow"
            );

            for pack in [
                IconPack::Classic,
                IconPack::Material,
                IconPack::Catppuccin,
                IconPack::Minimal,
            ] {
                for large in [false, true] {
                    let svg = EntryArt::of(pack, &dark, name, is_dir, deco, large)
                        .svg()
                        .unwrap_or_else(|| panic!("{pack:?} {name} large={large}: missing svg"));
                    assert!(svg.starts_with("<svg ") && !svg.contains("drop-shadow"));
                }
            }
        }
    }
}

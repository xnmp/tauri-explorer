//! File icon identity (`src/lib/domain/file-icon-identity.ts`): which
//! artwork in `components/icons/material/*.svg` a file draws, the folder
//! art, and the SVG preparation the renderer needs; the packs
//! ([`packs`]) build on it. GPUI-free; the UI rasterises the result
//! (`ui/icons.rs`).

use crate::domain::file_types::{self, IconCategory};

mod packs;
pub mod pixel;
pub use packs::*;

/// Every file identity the Material pack draws (`FILE_ICON_IDENTITIES`
/// without `folder`, which has its own artwork).
pub const IDENTITIES: &[&str] = &[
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
];

/// The Material SVG for a file identity: its symbol in the WebView's own
/// sprite ([`Sprite::Material`]), so both shells draw the same artwork.
/// Its tint is still a CSS `var()`: see [`resolve_css_vars`].
pub fn material_svg(identity: &str) -> Option<String> {
    let (view, attrs, body) = symbol(Sprite::Material, identity)?;
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{view}" height="{view}" viewBox="0 0 {view} {view}"{attrs}>{body}</svg>"#
    ))
}

/// `EXTENSIONS` in `file-icon-identity.ts`.
fn by_extension(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "react-ts",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "react-js",
        "py" | "pyw" => "python",
        "rs" => "rust",
        "go" => "go",
        "java" => "java",
        "rb" => "ruby",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hxx" => "cpp",
        "cs" => "csharp",
        "swift" => "swift",
        "kt" | "kts" => "kotlin",
        "php" => "php",
        "lua" => "lua",
        "html" | "htm" => "html",
        "css" | "less" => "css",
        "scss" | "sass" => "sass",
        "json" | "jsonc" | "json5" => "json",
        "yaml" | "yml" => "yaml",
        "md" | "markdown" | "mdx" => "markdown",
        "svelte" => "svelte",
        "vue" => "vue",
        "sh" | "bash" | "zsh" | "fish" | "ps1" | "bat" | "cmd" => "shell",
        "toml" | "ini" | "cfg" | "conf" | "env" | "properties" => "config",
        "jpg" | "jpeg" | "png" | "gif" | "bmp" | "svg" | "webp" | "ico" | "icns" | "avif" => {
            "image"
        }
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "zst" => "archive",
        "mp3" | "wav" | "flac" | "ogg" | "opus" | "aac" | "m4a" | "m4b" | "wma" | "aiff"
        | "aif" | "alac" => "audio",
        "pdf" => "pdf",
        "doc" | "docx" | "odt" | "rtf" => "word",
        "xls" | "xlsx" | "ods" | "csv" | "tsv" => "spreadsheet",
        "ppt" | "pptx" | "odp" => "presentation",
        "db" | "sqlite" | "sqlite3" | "sql" => "database",
        "ttf" | "otf" | "woff" | "woff2" => "font",
        "exe" | "msi" | "appimage" => "executable",
        "lnk" => "shortcut",
        "txt" | "log" => "text",
        _ => return None,
    })
}

/// `FILENAMES` in `file-icon-identity.ts` (matched lowercased).
fn by_filename(lower: &str) -> Option<&'static str> {
    Some(match lower {
        ".gitignore" | ".gitattributes" | ".gitmodules" => "git",
        ".dockerignore" | "dockerfile" | "docker-compose.yml" | "docker-compose.yaml" => "docker",
        ".env" | ".envrc" | ".editorconfig" | ".npmrc" | ".prettierrc" | ".eslintrc" => "config",
        "makefile" | "justfile" | "procfile" | "pkgbuild" => "shell",
        "gemfile" | "rakefile" | "brewfile" => "ruby",
        "license" | "changelog" | "authors" | "codeowners" => "text",
        _ => return None,
    })
}

/// The Material artwork a file draws (`identifyFile`). Folders are drawn by
/// [`folder_svg`], so callers only ask for files.
pub fn file_identity(name: &str) -> &'static str {
    let lower = name.to_lowercase();
    if let Some(id) = by_filename(&lower) {
        return id;
    }
    if lower.starts_with(".env.") {
        return "config";
    }
    let ext = file_types::extension(name);
    if file_types::is_video(&ext) {
        return "video";
    }
    if let Some(id) = by_extension(&ext) {
        return id;
    }
    if file_types::icon_category(name, false) == IconCategory::Code {
        "code"
    } else {
        "file"
    }
}

/// `getFileExtensionLabel` (`file-types.ts`): the extension in capitals,
/// at most 5 characters, or a well-known extensionless file's label; empty
/// for a folder or a name with neither.
pub fn extension_label(name: &str, is_dir: bool) -> String {
    if is_dir {
        return String::new();
    }
    let ext = file_types::extension(name);
    if ext.is_empty() {
        let label = match name {
            "Dockerfile" => "DOCK",
            "Makefile" => "MAKE",
            "Vagrantfile" => "VGRNT",
            "Procfile" => "PROC",
            "Rakefile" => "RAKE",
            "Gemfile" => "GEM",
            "Brewfile" => "BREW",
            "Justfile" => "JUST",
            "CMakeLists.txt" => "CMAKE",
            "PKGBUILD" => "PKG",
            _ => "",
        };
        return label.to_string();
    }
    ext.to_uppercase().chars().take(5).collect()
}

/// `MaterialFileIcon.svelte`: a large (Tiles) icon for a file with no
/// artwork of its own (`file`) draws the `file-label` sheet with its
/// extension label ("BIN") on it.
pub fn large_label(name: &str, is_dir: bool) -> Option<String> {
    if is_dir || file_identity(name) != "file" {
        return None;
    }
    let label = extension_label(name, false);
    (!label.is_empty()).then_some(label)
}

/// Replaces every CSS custom-property reference `var(--name, fallback)` in
/// an SVG with its fallback, as a browser does when the property is unset.
/// The Material SVGs tint through `var(--icon-pack-tint, #hex)`, which usvg
/// cannot parse. A `var()` without a fallback becomes `currentColor`;
/// nested fallbacks resolve to their innermost literal.
pub fn resolve_css_vars(svg: &str) -> String {
    resolve_css_vars_with(svg, &|_| None)
}

/// [`resolve_css_vars`] with the properties `set` gives a value (`--name`
/// to its value) taking it instead of their fallback.
pub fn resolve_css_vars_with(svg: &str, set: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(start) = rest.find("var(") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        // Find the matching close paren.
        let mut depth = 1usize;
        let mut end = None;
        for (i, ch) in after.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            // Unbalanced: keep the remainder verbatim.
            out.push_str(&rest[start..]);
            return out;
        };
        let inner = &after[..end];
        let (name, fallback) = match inner.find(',') {
            Some(comma) => (inner[..comma].trim(), Some(inner[comma + 1..].trim())),
            None => (inner.trim(), None),
        };
        let value = set(name).unwrap_or_else(|| match fallback {
            Some(fallback) => resolve_css_vars_with(fallback, set),
            None => "currentColor".to_string(),
        });
        out.push_str(&value);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// The WebView's icon sprites (`src/lib/components/icons/*-sprite.svg`,
/// built from the per-glyph files by `scripts/build-icon-sprites.mjs`),
/// read as they are: no artwork is copied into Rust.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sprite {
    Material,
    Classic,
    Minimal,
    Catppuccin,
    /// The special-folder badge glyphs (24-unit, stroked).
    FolderGlyphs,
    /// Single-colour UI chrome glyphs (`assets/ui-glyphs.svg`).
    UiGlyphs,
}

/// A sprite symbol split for nesting in a composed SVG: its viewBox width,
/// its presentation attributes (` fill="none"`, ...) for a wrapping `<g>`,
/// and its body.
pub type Symbol = (f32, String, &'static str);

/// Symbol `id` of `sprite`.
pub fn symbol(sprite: Sprite, id: &str) -> Option<&'static Symbol> {
    symbol_entry(sprite, id).map(|(_, symbol)| symbol)
}

/// Symbol `id` of `sprite`, with the id as the sprite spells it.
pub fn symbol_entry(sprite: Sprite, id: &str) -> Option<(&'static str, &'static Symbol)> {
    type Symbols =
        std::collections::HashMap<Sprite, std::collections::HashMap<&'static str, Symbol>>;
    static SPRITES: std::sync::OnceLock<Symbols> = std::sync::OnceLock::new();
    macro_rules! sprite {
        ($file:literal) => {
            include_str!(concat!("../../../../../src/lib/components/icons/", $file))
        };
    }
    SPRITES
        .get_or_init(|| {
            [
                (Sprite::Material, sprite!("material-sprite.svg")),
                (Sprite::Classic, sprite!("classic-sprite.svg")),
                (Sprite::Minimal, sprite!("minimal-sprite.svg")),
                (Sprite::Catppuccin, sprite!("catppuccin-sprite.svg")),
                (Sprite::FolderGlyphs, sprite!("folder-glyphs-sprite.svg")),
                (Sprite::UiGlyphs, include_str!("../../assets/ui-glyphs.svg")),
            ]
            .into_iter()
            .map(|(sprite, text)| (sprite, symbols(text)))
            .collect()
        })
        .get(&sprite)?
        .get_key_value(id)
        .map(|(id, symbol)| (*id, symbol))
}

/// Every `<symbol id="…">` of a sprite, by id.
fn symbols(sprite: &'static str) -> std::collections::HashMap<&'static str, Symbol> {
    let mut out = std::collections::HashMap::new();
    let mut rest = sprite;
    while let Some(open) = rest.find("<symbol ") {
        let Some(tag_end) = rest[open..].find('>').map(|i| open + i) else {
            break;
        };
        let tag = &rest[open..tag_end];
        let Some(close) = rest[tag_end..].find("</symbol>").map(|i| tag_end + i) else {
            break;
        };
        let attr = |name: &str| {
            let key = format!(" {name}=\"");
            let from = tag.find(&key)? + key.len();
            Some(&tag[from..from + tag[from..].find('"')?])
        };
        let view = attr("viewBox").and_then(|v| v.split_whitespace().nth(2)?.parse::<f32>().ok());
        if let (Some(id), Some(view)) = (attr("id"), view) {
            let paint = [
                "fill",
                "stroke",
                "stroke-width",
                "stroke-linecap",
                "stroke-linejoin",
            ]
            .into_iter()
            .filter_map(|n| attr(n).map(|v| format!(" {n}=\"{v}\"")))
            .collect();
            out.insert(id, (view, paint, &rest[tag_end + 1..close]));
        }
        rest = &rest[close..];
    }
    out
}

/// Text for an SVG `<text>`: a name may hold any character but NUL and
/// '/', so drop what XML 1.0 cannot carry (control characters other than
/// tab, LF and CR) and escape markup.
pub fn xml_escape(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r'))
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// What a folder icon carries on its body (`getFolderDecoration`): a link
/// arrow wins over the repository mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FolderDecoration {
    None,
    Linked,
    Repository,
}

impl FolderDecoration {
    pub fn of(is_symlink: bool, is_git_repo: bool) -> Self {
        if is_symlink {
            FolderDecoration::Linked
        } else if is_git_repo {
            FolderDecoration::Repository
        } else {
            FolderDecoration::None
        }
    }
}

/// The branch glyph's nodes in its own units (`REPOSITORY_GLYPH_NODES`):
/// two on the trunk, one on the branch.
const REPOSITORY_GLYPH_NODES: [(f32, f32); 3] = [(-4.0, -6.0), (-4.0, 6.0), (4.0, -3.0)];

/// Where a repository folder's branch glyph sits in the folder's viewBox
/// (`repositoryEmblem`): centred on the body and in its lower half, clear
/// of the bottom-right corner where the Tiles peek caret is drawn (#1477,
/// #1490).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RepositoryGlyph {
    /// The glyph's origin in viewBox units.
    pub cx: f32,
    pub cy: f32,
    /// ViewBox units per glyph unit.
    pub unit: f32,
    /// Line width in viewBox units.
    pub stroke: f32,
    /// Node disc radius in viewBox units.
    pub dot: f32,
    /// Open (stroked, unfilled) nodes: an outline pack at a legible size.
    pub ring: bool,
    /// Turned a quarter anticlockwise (`rotate(-90)`): lying on a photo
    /// folder's front flap.
    pub turned: bool,
}

const fn emblem(cx: f32, cy: f32, unit: f32, stroke: f32, dot: f32, ring: bool) -> RepositoryGlyph {
    RepositoryGlyph {
        cx,
        cy,
        unit,
        stroke,
        dot,
        ring,
        turned: false,
    }
}

impl RepositoryGlyph {
    /// The glyph on the filled (Material, Classic) 48-unit (Tiles) or
    /// 18-unit (Details/List) folder.
    pub fn of(large: bool) -> Self {
        if large {
            emblem(24.0, 30.6, 1.05, 3.0, 1.8, false)
        } else {
            emblem(9.0, 10.5, 0.37, 1.05, 0.72, false)
        }
    }

    /// Minimal's outline folder: its own 1.5-unit weight when large.
    pub fn outline(large: bool) -> Self {
        if large {
            emblem(24.0, 29.4, 1.0, 1.5, 2.3, true)
        } else {
            emblem(9.0, 10.5, 0.36, 1.0, 0.6, false)
        }
    }

    /// Catppuccin's 48-unit overlay on its 16-unit sprite folder.
    pub fn catppuccin(large: bool) -> Self {
        if large {
            emblem(21.0, 27.25, 1.1, 3.0, 2.6, true)
        } else {
            emblem(21.0, 27.0, 1.0, 3.0, 1.9, false)
        }
    }

    /// The glyph on a photo folder's front flap, below its photos
    /// (`thumbnail` surface), in every pack.
    pub fn thumbnail() -> Self {
        RepositoryGlyph {
            turned: true,
            ..emblem(24.0, 41.6, 0.33, 1.15, 0.72, false)
        }
    }

    /// The three node discs as (centre x, centre y, radius) in viewBox
    /// units; their union bounds the glyph's painted extent.
    pub fn nodes(&self) -> [(f32, f32, f32); 3] {
        REPOSITORY_GLYPH_NODES.map(|(x, y)| {
            // rotate(-90) maps glyph (x, y) to (y, -x).
            let (x, y) = if self.turned { (y, -x) } else { (x, y) };
            (self.cx + x * self.unit, self.cy + y * self.unit, self.dot)
        })
    }

    /// The glyph stroked in `ink` (`FolderDecoration.svelte`): filled nodes,
    /// or open rings whose lines stop at their edge
    /// (`repositoryGlyphPath`).
    pub fn svg(&self, ink: &str) -> String {
        let r = self.dot / self.unit;
        let gap = if self.ring { r } else { 0.0 };
        let fill = if self.ring { "none" } else { ink };
        let mut svg = format!(
            r#"<g class="git-repo-emblem" transform="translate({cx} {cy}) scale({unit}){turn}" stroke="{ink}" stroke-width="{sw}" fill="none"><path d="M-4 {a}V{b}M4 {c}C4 1.5-4 0-4 2.5"/>"#,
            cx = self.cx,
            cy = self.cy,
            unit = self.unit,
            turn = if self.turned { " rotate(-90)" } else { "" },
            sw = self.stroke / self.unit,
            a = gap - 6.0,
            b = 6.0 - gap,
            c = gap - 3.0,
        );
        for (x, y) in REPOSITORY_GLYPH_NODES {
            svg.push_str(&format!(
                r#"<circle cx="{x}" cy="{y}" r="{r}" fill="{fill}"/>"#
            ));
        }
        svg.push_str("</g>");
        svg
    }
}

/// `#rrggbb` for an opaque colour.
pub fn hex(rgb: (u8, u8, u8)) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb.0, rgb.1, rgb.2)
}

/// The large folder's back panel and front panel (`FolderIcon.svelte`).
pub(crate) const FOLDER_BACK: &str = "M2 10C2 7.2 3.79 5 6 5H14.34C15.4 5 16.42 5.5 17.17 6.5L20 10H42C44.21 10 46 12.2 46 15V38.75C46 41.5 44.21 43.75 42 43.75H6C3.79 43.75 2 41.5 2 38.75V10Z";
const FOLDER_FRONT: &str = "M2 20C2 17.9 3.34 16.25 5 16.25H43C44.66 16.25 46 17.9 46 20V41.25C46 43.3 44.66 45 43 45H5C3.34 45 2 43.3 2 41.25V20Z";
/// Open-folder outline in Catppuccin's 16x16 stroke style (#2625).
pub(super) const CATPPUCCIN_FOLDER_OPEN_SVG: &str = r#"<g fill="none" stroke="var(--vscode-ctp-text)" stroke-linecap="round" stroke-linejoin="round"><path d="M.5 12V3.5a1 1 0 011-1h4.5a1 1 0 011 1v1H12c.83 0 1.5.67 1.5 1.5v1"/><path d="M1.8 13.5H12.5a1 1 0 00.96-.72l1.4-4.5a.8.8 0 00-.76-1.03H3.5a1 1 0 00-.96.72L1.14 12.5a.8.8 0 00.66 1.0Z"/></g>"#;

/// A pack's folder (`FolderIcon.svelte`) in `fill`. Material and Classic
/// draw it filled: a body and a tab at 60% (small, 18-unit box) or a back
/// panel at 85% and a front panel (large, 48-unit box); Classic's large one
/// adds its baked shadow and a white highlight on the front's top edge.
/// Minimal draws its outline (the `folder*` symbols). A linked folder
/// carries the arrow and a repository folder the branch glyph, both in
/// `ink` ([`Folder::ink`]).
/// `badge` is a special-folder badge fragment
/// ([`crate::domain::special_folders::badge_svg`]), drawn over the body.
pub fn folder_svg(
    pack: IconPack,
    large: bool,
    fill: &str,
    decoration: FolderDecoration,
    ink: &str,
    badge: Option<&str>,
) -> String {
    folder_svg_state(pack, large, fill, decoration, ink, badge, false)
}

/// Like [`folder_svg`], drawing an open-folder silhouette when `open` is true
/// (used by expanded folders in the Miller folder tree, #2625).
pub fn folder_svg_state(
    pack: IconPack,
    large: bool,
    fill: &str,
    decoration: FolderDecoration,
    ink: &str,
    badge: Option<&str>,
    open: bool,
) -> String {
    let view = if large { 48 } else { 18 };
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{view}" height="{view}" viewBox="0 0 {view} {view}" fill="none">"#
    );
    let outline = pack == IconPack::Minimal;
    if outline {
        if open && !large {
            svg.push_str(&format!(
                r#"<path d="M2.5 13.5V5.5C2.5 4.67 3.17 4 4 4H6.8L8.5 5.75H13.5C14.33 5.75 15 6.42 15 7.25V8.25" stroke="{fill}" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/><path d="M2.5 13.5L3.9 8.25H16L14.5 13.5C14.35 14.08 13.83 14.5 13.23 14.5H3.5C2.95 14.5 2.5 14.05 2.5 13.5Z" stroke="{fill}" stroke-width="1.25" stroke-linejoin="round"/>"#
            ));
        } else {
            let file = if large { "folder" } else { "folder-small" };
            if let Some((_, attrs, body)) = symbol(Sprite::Minimal, file) {
                svg.push_str(&format!("<g{attrs}>{body}</g>").replace("currentColor", fill));
            }
        }
    } else if large {
        if pack == IconPack::Classic {
            svg.push_str(&format!(
                r##"<g transform="translate(0 1.5)" opacity="0.2"><path d="{FOLDER_BACK}" fill="#000"/><path d="{FOLDER_FRONT}" fill="#000"/></g>"##
            ));
        }
        svg.push_str(&format!(
            r#"<path d="{FOLDER_BACK}" fill="{fill}" opacity="0.85"/>"#
        ));
        svg.push_str(&format!(r#"<path d="{FOLDER_FRONT}" fill="{fill}"/>"#));
        if pack == IconPack::Classic {
            svg.push_str(r##"<path d="M2 20C2 17.9 3.34 16.25 5 16.25H43C44.66 16.25 46 17.9 46 20V21.25H2V20Z" fill="#fff" opacity="0.25"/>"##);
        }
    } else if open {
        svg.push_str(&format!(
            r#"<path d="M2 5.5C2 4.67 2.67 4 3.5 4H6.38C6.78 4 7.16 4.16 7.44 4.44L8.5 5.5H13.5C14.33 5.5 15 6.17 15 7V13C15 13.83 14.33 14.5 13.5 14.5H3.5C2.67 14.5 2 13.83 2 13V5.5Z" fill="{fill}" opacity="0.55"/>"#
        ));
        svg.push_str(&format!(
            r#"<path d="M3.8 8.2H15.5C16.12 8.2 16.56 8.79 16.38 9.38L15.0 13.7C14.84 14.18 14.39 14.5 13.88 14.5H3.4C2.72 14.5 2.24 13.84 2.45 13.19L3.8 8.2Z" fill="{fill}"/>"#
        ));
    } else {
        svg.push_str(&format!(r#"<path d="M2.5 7.5C2.5 6.94772 2.94772 6.5 3.5 6.5H14.5C15.0523 6.5 15.5 6.94772 15.5 7.5V12.5C15.5 13.6046 14.6046 14.5 13.5 14.5H4.5C3.39543 14.5 2.5 13.6046 2.5 12.5V7.5Z" fill="{fill}"/>"#));
        svg.push_str(&format!(r#"<path d="M2 5.5C2 4.67157 2.67157 4 3.5 4H6.17157C6.43679 4 6.69114 4.10536 6.87868 4.29289L8.12132 4.29289C8.30886 4.10536 8.56321 4 8.82843 4H13C13.8284 4 14.5 4.67157 14.5 5.5V6.5H2V5.5Z" fill="{fill}" opacity="0.6"/>"#));
    }
    if let Some(badge) = badge {
        svg.push_str(badge);
    }
    let glyph = if outline {
        RepositoryGlyph::outline(large)
    } else {
        RepositoryGlyph::of(large)
    };
    svg.push_str(&emblem_svg(decoration, large, glyph, ink));
    svg.push_str("</svg>");
    svg
}

/// A folder's emblem (`FolderDecoration.svelte`) as SVG elements in its
/// 48-unit (`large`) or 18-unit box: a linked folder's arrow, or a
/// repository's branch glyph at `glyph`, both in `ink`.
pub fn emblem_svg(
    decoration: FolderDecoration,
    large: bool,
    glyph: RepositoryGlyph,
    ink: &str,
) -> String {
    match decoration {
        FolderDecoration::None => String::new(),
        FolderDecoration::Linked => format!(
            r#"<path d="{}" stroke="{ink}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"/>"#,
            if large {
                "M18 34L30 22M30 22H21M30 22V31"
            } else {
                "M7 12L11 8M11 8H8M11 8V11"
            },
            if large { 2.5 } else { 1.3 },
        ),
        FolderDecoration::Repository => glyph.svg(ink),
    }
}

#[cfg(test)]
mod label_tests {
    use super::*;

    #[test]
    fn extension_labels_follow_the_webview() {
        assert_eq!(extension_label("archive.bin", false), "BIN");
        assert_eq!(extension_label("a.Tar.Zst", false), "ZST");
        assert_eq!(extension_label("data.longextension", false), "LONGE");
        assert_eq!(extension_label("Makefile", false), "MAKE");
        assert_eq!(extension_label("README", false), "");
        assert_eq!(extension_label(".bashrc", false), "");
        assert_eq!(extension_label("dir.d", true), "");
        // Only files with no artwork of their own carry it in Tiles.
        assert_eq!(large_label("archive.bin", false).as_deref(), Some("BIN"));
        assert_eq!(large_label("main.rs", false), None);
        assert_eq!(large_label("README", false), None);
        assert!(material_svg("file-label").is_some());
    }
}

#[cfg(test)]
mod tests {

    /// #821 (`html-document-icons.spec`): html, htm and their upper-case
    /// spellings share the web-document artwork; neighbours do not.
    #[test]
    fn html_aliases_share_the_web_document_glyph() {
        for name in ["index.html", "about.htm", "UPPER.HTML", "Mixed.Htm"] {
            assert_eq!(file_identity(name), "html", "{name}");
        }
        for name in ["script.js", "scene.svg", "notes.txt", "page.xhtml"] {
            assert_ne!(file_identity(name), "html", "{name}");
        }
        assert!(material_svg("html").is_some());
    }

    use super::*;

    #[test]
    fn identities_follow_the_webview_tables() {
        assert_eq!(file_identity("crew.csv"), "spreadsheet");
        assert_eq!(file_identity("package.json"), "json");
        assert_eq!(file_identity("README.md"), "markdown");
        assert_eq!(file_identity("todo.txt"), "text");
        assert_eq!(file_identity("main.RS"), "rust");
        assert_eq!(file_identity("App.tsx"), "react-ts");
        assert_eq!(file_identity("clip.mkv"), "video");
        assert_eq!(file_identity("song.flac"), "audio");
    }

    #[test]
    fn filenames_win_over_extensions_and_env_files_are_config() {
        assert_eq!(file_identity("Dockerfile"), "docker");
        assert_eq!(file_identity(".gitignore"), "git");
        assert_eq!(file_identity("docker-compose.yml"), "docker");
        assert_eq!(file_identity(".env.local"), "config");
        assert_eq!(file_identity("LICENSE"), "text");
    }

    #[test]
    fn unknown_and_degenerate_names_draw_the_generic_file() {
        assert_eq!(file_identity("archive.bin"), "file");
        assert_eq!(file_identity(""), "file");
        assert_eq!(file_identity("."), "file");
        assert_eq!(file_identity("noext"), "file");
        assert_eq!(file_identity(&"x".repeat(10_000)), "file");
    }

    #[test]
    fn every_identity_has_bundled_artwork() {
        for id in IDENTITIES {
            assert!(
                file_identity_artwork(id).is_some(),
                "no artwork bundled for {id}"
            );
        }
    }

    fn file_identity_artwork(id: &str) -> Option<String> {
        material_svg(id)
    }

    #[test]
    fn css_vars_resolve_to_their_fallbacks() {
        assert_eq!(
            resolve_css_vars(r#"<rect fill="var(--icon-pack-tint, #2384e8)"/>"#),
            r##"<rect fill="#2384e8"/>"##
        );
        assert_eq!(
            resolve_css_vars("a var(--x, var(--y, #fff)) b var(--z) c"),
            "a #fff b currentColor c"
        );
        assert_eq!(resolve_css_vars("plain"), "plain");
        // Unbalanced input is kept, not dropped or looped on.
        assert_eq!(resolve_css_vars("x var(--a, #fff"), "x var(--a, #fff");
    }

    #[test]
    fn every_bundled_svg_parses_once_vars_are_resolved() {
        for id in IDENTITIES {
            let svg = resolve_css_vars(&material_svg(id).unwrap());
            assert!(!svg.contains("var("), "{id} still has a var()");
            usvg::Tree::from_str(&svg, &usvg::Options::default())
                .unwrap_or_else(|e| panic!("{id}: {e}"));
        }
    }

    #[test]
    fn folder_artwork_parses_for_every_decoration() {
        for large in [false, true] {
            for deco in [
                FolderDecoration::None,
                FolderDecoration::Linked,
                FolderDecoration::Repository,
            ] {
                let svg = folder_svg(IconPack::Material, large, "#e8a800", deco, "#f5f5f7", None);
                let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).unwrap();
                assert_eq!(tree.size().width(), if large { 48.0 } else { 18.0 });
            }
        }
    }

    /// `git-repository-badge.spec.ts` (R:comp-11): the repository folder
    /// carries the branch glyph, three node discs knocked out in the
    /// background ink, centred on the icon (within 6% of its width), left of
    /// 80% of it, and no corner badge or plate; ordinary folders carry none.
    #[test]
    fn the_repository_glyph_is_centred_on_the_body_and_clear_of_the_corner() {
        for large in [false, true] {
            let side = if large { 48.0 } else { 18.0 };
            let svg = folder_svg(
                IconPack::Material,
                large,
                "#336699",
                FolderDecoration::Repository,
                "#fafafa",
                None,
            );
            assert_eq!(svg.matches("<circle").count(), 3, "{svg}");
            assert_eq!(svg.matches(r##"fill="#fafafa""##).count(), 3);
            assert!(svg.contains(r##"stroke="#fafafa""##));
            assert!(!svg.contains("badge") && !svg.contains("plate"));
            usvg::Tree::from_str(&svg, &usvg::Options::default()).unwrap();

            let nodes = RepositoryGlyph::of(large).nodes();
            let left = nodes.iter().map(|n| n.0 - n.2).fold(f32::MAX, f32::min);
            let right = nodes.iter().map(|n| n.0 + n.2).fold(f32::MIN, f32::max);
            let top = nodes.iter().map(|n| n.1 - n.2).fold(f32::MAX, f32::min);
            let bottom = nodes.iter().map(|n| n.1 + n.2).fold(f32::MIN, f32::max);
            assert!(
                ((left + right) / 2.0 - side / 2.0).abs() < side * 0.06,
                "{large}"
            );
            assert!(right < side * 0.8, "{large}: {right}");
            // On the folder's front body (below the tab), inside the icon.
            assert!(
                top > side * 0.25 && bottom < side,
                "{large}: {top}..{bottom}"
            );

            let plain = folder_svg(
                IconPack::Material,
                large,
                "#336699",
                FolderDecoration::None,
                "#fafafa",
                None,
            );
            assert!(!plain.contains("<circle") && !plain.contains("git-repo-emblem"));
        }
    }

    #[test]
    fn a_link_wins_over_the_repository_mark() {
        assert_eq!(FolderDecoration::of(true, true), FolderDecoration::Linked);
        assert_eq!(
            FolderDecoration::of(false, true),
            FolderDecoration::Repository
        );
        assert_eq!(FolderDecoration::of(false, false), FolderDecoration::None);
    }
}

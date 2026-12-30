//! The Pixel icon pack (#2388): 16-colour, 16x16 icons after 90s desktops,
//! and the one-colour glyphs Bevel's buttons carry. Drawn here as text, one
//! character a pixel, and composed to SVG, so every size is the same pixels.

use super::{file_identity, hex, FolderDecoration};
use crate::domain::file_types::{self, IconCategory};
use crate::domain::theme::{Rgba, ThemeTokens};

const SIZE: usize = 16;
type Grid = [&'static str; SIZE];

/// The largest whole multiple of the grid within `size`, or `size` itself
/// below one: at any other the pixels come out uneven.
pub fn whole_size(size: f32) -> f32 {
    let grid = SIZE as f32;
    if size < grid {
        size
    } else {
        (size / grid).floor() * grid
    }
}

/// One picture of the pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picture {
    Folder,
    OpenFolder,
    Text,
    Code,
    Web,
    Image,
    Pdf,
    Shell,
    Archive,
    Audio,
    Movie,
    Blank,
    Home,
    Downloads,
    Videos,
    Music,
    Trash,
    Drive,
}

/// Each picture. `.` is clear; [`ink`] names the other inks.
#[rustfmt::skip]
const ART: &[(Picture, Grid)] = &[
    (Picture::Folder, [
        "................",
        "..kkkkk.........",
        ".klllllk........",
        ".kyyyyyykkkkkk..",
        ".klllllllllllyk.",
        ".klyyyyyyyyyyYk.",
        ".klyyyyyyyyyyYk.",
        ".klyyyyyyyyyyYk.",
        ".klyyyyyyyyyyYk.",
        ".klyyyyyyyyyyYk.",
        ".klyyyyyyyyyyYk.",
        ".klyyyyyyyyyyYk.",
        ".kYYYYYYYYYYYYk.",
        "..kkkkkkkkkkkk..",
        "................",
        "................",
    ]),
    (Picture::OpenFolder, [
        "................",
        "..kkkkk.........",
        ".klllllk........",
        ".kyyyyyykkkkk...",
        ".klllllllllyYk..",
        ".klyyyyyyyyyYk..",
        ".klykkkkkkkkkkkk",
        ".klkllllllllllYk",
        ".kyklyyyyyyyyYk.",
        ".kyklyyyyyyyyYk.",
        ".kklyyyyyyyyYk..",
        ".kklyyyyyyyyYk..",
        ".kYYYYYYYYYYk...",
        "..kkkkkkkkkkk...",
        "................",
        "................",
    ]),
    (Picture::Text, [
        "................",
        "..kkkkkkkkk.....",
        "..kwwwwwwwkk....",
        "..kwwwwwwwksk...",
        "..kwwwwwwwkkkk..",
        "..kwwwwwwwwwwk..",
        "..kwggggggggwk..",
        "..kwwwwwwwwwwk..",
        "..kwggggggwwwk..",
        "..kwwwwwwwwwwk..",
        "..kwggggggggwk..",
        "..kwwwwwwwwwwk..",
        "..kwgggggwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kkkkkkkkkkkk..",
    ]),
    (Picture::Code, [
        "................",
        "..kkkkkkkkk.....",
        "..kwwwwwwwkk....",
        "..kwwwwwwwksk...",
        "..kwwwwwwwkkkk..",
        "..kwwwwwwwwwwk..",
        "..kwwwbwwwbwwk..",
        "..kwwbwwwwwbwk..",
        "..kwbwwwwwwwwk..",
        "..kwwbwwwwwbwk..",
        "..kwwwbwwwbwwk..",
        "..kwwwwwwwwwwk..",
        "..kwrrrrrwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kkkkkkkkkkkk..",
    ]),
    (Picture::Web, [
        "................",
        "..kkkkkkkkk.....",
        "..kwwwwwwwkk....",
        "..kwwwwwwwksk...",
        "..kwwwwwwwkkkk..",
        "..kwwbbbbbwwwk..",
        "..kwbnnbbbbwwk..",
        "..kbnnnnbnnbwk..",
        "..kbnnnbbnnbwk..",
        "..kbbnnbbbnbwk..",
        "..kbbnbbbbbbwk..",
        "..kbbbbbnnbbwk..",
        "..kwbbbnnnbwwk..",
        "..kwwbbbbbwwwk..",
        "..kwwwwwwwwwwk..",
        "..kkkkkkkkkkkk..",
    ]),
    (Picture::Image, [
        "................",
        "..kkkkkkkkk.....",
        "..kwwwwwwwkk....",
        "..kwwwwwwwksk...",
        "..kwwwwwwwkkkk..",
        "..kwbbbbbbbbwk..",
        "..kwbccccccywk..",
        "..kwbcccccyywk..",
        "..kwbccnccccwk..",
        "..kwbcnnncncwk..",
        "..kwbnnnnnnnwk..",
        "..kwbnnnnnnnwk..",
        "..kwbbbbbbbbwk..",
        "..kwwwwwwwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kkkkkkkkkkkk..",
    ]),
    (Picture::Pdf, [
        "................",
        "..kkkkkkkkk.....",
        "..kwwwwwwwkk....",
        "..kwwwwwwwksk...",
        "..kwwwwwwwkkkk..",
        "..kwrrrrrrrrwk..",
        "..kwrwwrwwrwwk..",
        "..kwrwrwrwrwwk..",
        "..kwrrrrrrrrwk..",
        "..kwwwwwwwwwwk..",
        "..kwggggggggwk..",
        "..kwwwwwwwwwwk..",
        "..kwggggggwwwk..",
        "..kwwwwwwwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kkkkkkkkkkkk..",
    ]),
    (Picture::Shell, [
        "................",
        "..kkkkkkkkk.....",
        "..kwwwwwwwkk....",
        "..kwwwwwwwksk...",
        "..kwwwwwwwkkkk..",
        "..kwkkkkkkkkwk..",
        "..kwknkkkkkkwk..",
        "..kwkknkkkkkwk..",
        "..kwknkkkkkkwk..",
        "..kwkkknnnkkwk..",
        "..kwkkkkkkkkwk..",
        "..kwwwwwwwwwwk..",
        "..kwggggggwwwk..",
        "..kwwwwwwwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kkkkkkkkkkkk..",
    ]),
    (Picture::Archive, [
        "................",
        "..kkkkkkkkk.....",
        "..kwwwwwwwkk....",
        "..kwwwwwwwksk...",
        "..kwwwwwwwkkkk..",
        "..kwwwwykwwwwk..",
        "..kwwwwkywwwwk..",
        "..kwwwwykwwwwk..",
        "..kwwwwkywwwwk..",
        "..kwwwwykwwwwk..",
        "..kwwwyyyywwwk..",
        "..kwwwykkywwwk..",
        "..kwwwyyyywwwk..",
        "..kwwwwwwwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kkkkkkkkkkkk..",
    ]),
    (Picture::Audio, [
        "................",
        "..kkkkkkkkk.....",
        "..kwwwwwwwkk....",
        "..kwwwwwwwksk...",
        "..kwwwwwwwkkkk..",
        "..kwwwwwwwwwwk..",
        "..kwwwppppppwk..",
        "..kwwwpwwwwpwk..",
        "..kwwwpwwwwpwk..",
        "..kwwwpwwwwpwk..",
        "..kwwpppwwppwk..",
        "..kwwpppwwppwk..",
        "..kwwwwwwwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kkkkkkkkkkkk..",
    ]),
    (Picture::Movie, [
        "................",
        "..kkkkkkkkk.....",
        "..kwwwwwwwkk....",
        "..kwwwwwwwksk...",
        "..kwwwwwwwkkkk..",
        "..kwkkkkkkkkwk..",
        "..kwkwkwkwkwwk..",
        "..kwkkkkkkkkwk..",
        "..kwkccwccccwk..",
        "..kwkccwwcccwk..",
        "..kwkccwccccwk..",
        "..kwkkkkkkkkwk..",
        "..kwkwkwkwkwwk..",
        "..kwkkkkkkkkwk..",
        "..kwwwwwwwwwwk..",
        "..kkkkkkkkkkkk..",
    ]),
    (Picture::Blank, [
        "................",
        "..kkkkkkkkk.....",
        "..kwwwwwwwkk....",
        "..kwwwwwwwksk...",
        "..kwwwwwwwkkkk..",
        "..kwwwwwwwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kwwwwwwwwwwk..",
        "..kkkkkkkkkkkk..",
    ]),
    (Picture::Home, [
        "................",
        ".......kk.......",
        "......krrk.kk...",
        ".....krrrrkrk...",
        "....krrrrrrrk...",
        "...krrrrrrrrk...",
        "..krrrrrrrrrrk..",
        ".krrrrrrrrrrrrk.",
        ".kkkwwwwwwwwkkk.",
        "...kwwkkkwwwk...",
        "...kwwkokwbwk...",
        "...kwwkokwbwk...",
        "...kwwkokwwwk...",
        "...kwwkokwwwk...",
        "...kkkkkkkkkk...",
        "................",
    ]),
    (Picture::Downloads, [
        "................",
        "......kkkk......",
        "......kbbk......",
        "......kbbk......",
        "......kbbk......",
        "...kkkkbbkkkk...",
        "....kbbbbbbk....",
        ".....kbbbbk.....",
        "......kbbk......",
        ".......kk.......",
        ".kkk........kkk.",
        ".kskkkkkkkkkksk.",
        ".kssssssssssssk.",
        ".kggggggggggggk.",
        ".kkkkkkkkkkkkkk.",
        "................",
    ]),
    (Picture::Videos, [
        "................",
        ".kkkkkkkkkkkkkk.",
        ".kwkwkwkwkwkwkk.",
        ".kkkkkkkkkkkkkk.",
        ".kcccccccccccck.",
        ".kccccwccccccck.",
        ".kccccwwcccccck.",
        ".kccccwwwccccck.",
        ".kccccwwcccccck.",
        ".kccccwccccccck.",
        ".kcccccccccccck.",
        ".kkkkkkkkkkkkkk.",
        ".kwkwkwkwkwkwkk.",
        ".kkkkkkkkkkkkkk.",
        "................",
        "................",
    ]),
    (Picture::Music, [
        "................",
        ".....kkkkkkkkk..",
        ".....kppppppppk.",
        ".....kppppppppk.",
        ".....kkkkkkkkkk.",
        ".....kk......kk.",
        ".....kk......kk.",
        ".....kk......kk.",
        ".....kk......kk.",
        ".....kk......kk.",
        "..kkkkk...kkkkk.",
        ".kppppk..kppppk.",
        ".kppppk..kppppk.",
        "..kkkk....kkkk..",
        "................",
        "................",
    ]),
    (Picture::Trash, [
        "................",
        "......kkkk......",
        "..kkkkkkkkkkkk..",
        "..kssssssssssk..",
        "..kkkkkkkkkkkk..",
        "...kwsgsgsgsk...",
        "...kwsgsgsgsk...",
        "...kwsgsgsgsk...",
        "...kwsgsgsgsk...",
        "...kwsgsgsgsk...",
        "...kwsgsgsgsk...",
        "...kwsgsgsgsk...",
        "...kssssssssk...",
        "....kkkkkkkk....",
        "................",
        "................",
    ]),
    (Picture::Drive, [
        "................",
        "................",
        "................",
        "................",
        "..kkkkkkkkkkkk..",
        ".kwwwwwwwwwwwwk.",
        ".kwsssssssssssk.",
        ".kwskkkkkkkkssk.",
        ".kwsssssssssssk.",
        ".kwssssssssnnsk.",
        ".kggggggggggggk.",
        ".kkkkkkkkkkkkkk.",
        "................",
        "................",
        "................",
        "................",
    ]),
];

/// A linked folder's or shortcut's arrow, over the bottom left corner.
#[rustfmt::skip]
const LINK: Grid = [
    "................",
    "................",
    "................",
    "................",
    "................",
    "................",
    "................",
    "................",
    "kkkkkkkk........",
    "kwwwwwwk........",
    "kwwbbbbk........",
    "kwwwbbbk........",
    "kwwbbbbk........",
    "kwbbwwbk........",
    "kwbwwwwk........",
    "kkkkkkkk........",
];

/// The branch on a repository's folder.
#[rustfmt::skip]
const BRANCH: Grid = [
    "................",
    "................",
    "................",
    "................",
    "................",
    ".....kk...kk....",
    ".....kk...kk....",
    ".....k.....k....",
    ".....k....k.....",
    ".....kkkkk......",
    ".....kk.........",
    ".....kk.........",
    "................",
    "................",
    "................",
    "................",
];

/// One-colour glyphs by the name of the artwork they stand in for.
#[rustfmt::skip]
const GLYPHS: &[(&str, &[&str])] = &[
    ("nav-back", &["....x...", "...xx...", "..xxxxxx", ".xxxxxxx", "..xxxxxx", "...xx...", "....x..."]),
    ("nav-forward", &["...x....", "...xx...", "xxxxxx..", "xxxxxxx.", "xxxxxx..", "...xx...", "...x...."]),
    ("nav-up", &["...x...", "..xxx..", ".xxxxx.", "xxxxxxx", "..xxx..", "..xxx..", "..xxx.."]),
    ("win-close", &["xx....xx", ".xx..xx.", "..xxxx..", "...xx...", "..xxxx..", ".xx..xx.", "xx....xx"]),
    ("win-minimize", &["........", "........", "........", "........", "........", "xxxxxx..", "xxxxxx.."]),
    ("win-maximize", &["xxxxxxxxx", "xxxxxxxxx", "x.......x", "x.......x", "x.......x", "x.......x", "x.......x", "xxxxxxxxx"]),
    ("plus", &["...x...", "...x...", "...x...", "xxxxxxx", "...x...", "...x...", "...x..."]),
    ("scroll-up", &["...x...", "..xxx..", ".xxxxx.", "xxxxxxx"]),
    ("scroll-down", &["xxxxxxx", ".xxxxx.", "..xxx..", "...x..."]),
    ("scroll-left", &["...x", "..xx", ".xxx", "xxxx", ".xxx", "..xx", "...x"]),
    ("scroll-right", &["x...", "xx..", "xxx.", "xxxx", "xxx.", "xx..", "x..."]),
    ("win-restore", &["..xxxxxxx", "..xxxxxxx", "..x.....x", "xxxxxxx.x", "xxxxxxx.x", "x.....xxx", "x.....x..", "xxxxxxx.."]),
    ("nav-refresh", &["..xxx..x", ".x...xxx", "x...xxxx", "x.......", "x......x", ".x....x.", "..xxxx.."]),
];

fn mix(c: Rgba, with: u32, keep: f32) -> (u8, u8, u8) {
    let m = c.mix(Rgba::hex(with), keep);
    (m.0, m.1, m.2)
}

/// An ink's colour. The three yellows are the folder's: its fill, lit and
/// shaded.
fn ink(c: char, folder: Rgba, line: Rgba) -> (u8, u8, u8) {
    match c {
        'k' => (line.0, line.1, line.2),
        'w' => (255, 255, 255),
        'y' => (folder.0, folder.1, folder.2),
        'l' => mix(folder, 0xffffff, 45.0),
        'Y' => mix(folder, 0x000000, 72.0),
        'g' => (128, 128, 128),
        's' => (192, 192, 192),
        'b' => (31, 79, 191),
        'c' => (56, 182, 200),
        'r' => (200, 50, 43),
        'n' => (47, 143, 58),
        'p' => (122, 63, 160),
        _ => (224, 138, 30),
    }
}

/// The path of every `want` pixel of `rows`, a run of them at a time.
fn runs(rows: &[&str], want: char) -> String {
    let mut path = String::new();
    for (y, row) in rows.iter().enumerate() {
        let row: Vec<char> = row.chars().collect();
        let mut x = 0;
        while x < row.len() {
            let len = row[x..].iter().take_while(|c| **c == want).count();
            if len > 0 {
                path.push_str(&format!("M{x} {y}h{len}v1H{x}z"));
            }
            x += len.max(1);
        }
    }
    path
}

fn layer(grid: &Grid, folder: Rgba, line: Rgba) -> String {
    let mut inks: Vec<char> = grid.iter().flat_map(|r| r.chars()).collect();
    inks.sort_unstable();
    inks.dedup();
    inks.into_iter()
        .filter(|c| *c != '.')
        .map(|c| {
            format!(
                r#"<path fill="{}" d="{}"/>"#,
                hex(ink(c, folder, line)),
                runs(grid, c)
            )
        })
        .collect()
}

fn document(width: usize, height: usize, body: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" shape-rendering="crispEdges">{body}</svg>"#
    )
}

/// What an entry draws in the pack: its picture, the folder's colour and
/// whether it carries the link arrow or the branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pixel {
    pub picture: Picture,
    pub folder: Rgba,
    /// What outlines are drawn in.
    pub line: Rgba,
    pub linked: bool,
    /// The branch glyph's colour, on a repository.
    pub branch: Option<Rgba>,
}

impl Pixel {
    pub fn of(t: &ThemeTokens, name: &str, is_dir: bool, decoration: FolderDecoration) -> Self {
        Pixel {
            picture: if is_dir {
                Picture::Folder
            } else {
                Picture::of_file(name)
            },
            folder: match decoration {
                FolderDecoration::Repository => t.git_badge,
                _ => t.folder,
            },
            linked: decoration == FolderDecoration::Linked,
            branch: (decoration == FolderDecoration::Repository).then_some(t.git_badge_glyph),
            ..Pixel::picture(t, Picture::Folder)
        }
    }

    /// `picture` in theme `t`'s colours. A picture that is all outline takes
    /// the text's colour on a dark ground, where black would not show.
    pub fn picture(t: &ThemeTokens, picture: Picture) -> Self {
        let outline = matches!(
            picture,
            Picture::Music | Picture::Downloads | Picture::Trash | Picture::Home
        );
        Pixel {
            picture,
            folder: t.folder,
            line: if outline && t.dark {
                t.text_primary
            } else {
                Rgba::hex(0x000000)
            },
            linked: false,
            branch: None,
        }
    }

    pub fn svg(&self) -> Option<String> {
        let (_, grid) = ART.iter().find(|(p, _)| *p == self.picture)?;
        let mut body = layer(grid, self.folder, self.line);
        if self.linked {
            body.push_str(&layer(&LINK, self.folder, Rgba::hex(0x000000)));
        }
        if let Some(ink) = self.branch {
            body.push_str(&layer(&BRANCH, self.folder, ink));
        }
        Some(document(SIZE, SIZE, &body))
    }
}

impl Picture {
    /// A file's picture, from its kind.
    fn of_file(name: &str) -> Picture {
        let ext = file_types::extension(name);
        if ext == "pdf" {
            return Picture::Pdf;
        }
        if file_identity(name) == "html" {
            return Picture::Web;
        }
        match file_types::icon_category(name, false) {
            IconCategory::Document => Picture::Text,
            IconCategory::Image => Picture::Image,
            IconCategory::Archive => Picture::Archive,
            IconCategory::Code => Picture::Code,
            IconCategory::Media if file_types::is_video(&ext) => Picture::Movie,
            IconCategory::Media => Picture::Audio,
            IconCategory::Executable => Picture::Shell,
            IconCategory::Default => Picture::Blank,
        }
    }

    /// The picture that stands in for a sidebar glyph, if there is one.
    pub fn for_glyph(name: &str) -> Option<Picture> {
        Some(match name {
            "drive" => Picture::Drive,
            "download" => Picture::Downloads,
            "document" => Picture::Text,
            "picture" => Picture::Image,
            "video" => Picture::Videos,
            "music" => Picture::Music,
            "home" | "anchor-home" => Picture::Home,
            "bookmark-folder" | "recent-folder" => Picture::Folder,
            "recycle-bin" => Picture::Trash,
            _ => return None,
        })
    }
}

/// The pixel glyph that stands in for the artwork `name`: its SVG in `color`
/// and its side in design pixels.
pub fn glyph(name: &str, color: Rgba) -> Option<(String, f32)> {
    let (_, rows) = GLYPHS.iter().find(|(n, _)| *n == name)?;
    let (w, h) = (rows.iter().map(|r| r.len()).max()?, rows.len());
    // Artwork is square: the glyph sits in the middle of its box.
    let side = w.max(h);
    let (dx, dy) = ((side - w) / 2, (side - h) / 2);
    let path = format!(
        r#"<path transform="translate({dx} {dy})" fill="{}" d="{}"/>"#,
        hex((color.0, color.1, color.2)),
        runs(rows, 'x')
    );
    Some((document(side, side, &path), side as f32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::theme::LIGHT;

    #[test]
    fn every_picture_is_a_full_grid_drawn_once() {
        for (p, grid) in ART.iter() {
            assert!(grid.iter().all(|r| r.len() == SIZE), "{p:?}");
            assert_eq!(ART.iter().filter(|(q, _)| q == p).count(), 1, "{p:?}");
        }
        for mark in [LINK, BRANCH] {
            assert!(mark.iter().all(|r| r.len() == SIZE));
        }
    }

    #[test]
    fn files_take_the_picture_of_their_kind() {
        let of = |name: &str| Pixel::of(&LIGHT, name, false, FolderDecoration::None).picture;
        for (name, want) in [
            ("report.PDF", Picture::Pdf),
            ("photo.png", Picture::Image),
            ("main.rs", Picture::Code),
            ("page.HTML", Picture::Web),
            ("a.zip", Picture::Archive),
            ("a.mp4", Picture::Movie),
            ("a.mp3", Picture::Audio),
            ("no-extension", Picture::Blank),
            ("", Picture::Blank),
        ] {
            assert_eq!(of(name), want, "{name}");
        }
    }

    #[test]
    fn folders_follow_the_theme_and_show_links_and_repositories() {
        let of = |d| Pixel::of(&LIGHT, "x", true, d);
        let plain = of(FolderDecoration::None);
        assert_eq!((plain.folder, plain.linked), (LIGHT.folder, false));
        assert!(plain.svg().unwrap().contains(&hex((
            LIGHT.folder.0,
            LIGHT.folder.1,
            LIGHT.folder.2
        ))));
        let repository = of(FolderDecoration::Repository);
        assert_eq!(repository.folder, LIGHT.git_badge);
        // By its glyph too: a theme can give both folders one colour (#2624).
        let same_colour = Pixel {
            folder: plain.folder,
            ..repository
        };
        assert_ne!(same_colour.svg(), plain.svg());
        let linked = of(FolderDecoration::Linked);
        assert!(linked.linked && linked.svg() != plain.svg());
    }

    #[test]
    fn icons_draw_at_whole_multiples_of_their_grid() {
        for (size, want) in [(12., 12.), (16., 16.), (18., 16.), (48., 48.), (61., 48.)] {
            assert_eq!(whole_size(size), want);
        }
    }

    #[test]
    fn runs_cover_each_pixel_once() {
        assert_eq!(
            runs(&["xx.x", "...x"], 'x'),
            "M0 0h2v1H0zM3 0h1v1H3zM3 1h1v1H3z"
        );
        assert_eq!(runs(&["", "."], 'x'), "");
    }
}

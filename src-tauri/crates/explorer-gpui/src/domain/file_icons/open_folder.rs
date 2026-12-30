//! The folder standing open, in each pack: the open rows of the Miller tree
//! (#2625).

use super::*;
use crate::domain::special_folders;

/// The pack's `folder`, standing open.
const CATPPUCCIN_OPEN_FOLDER: &str = r#"<path fill="none" stroke="var(--vscode-ctp-text)" stroke-linecap="round" stroke-linejoin="round" d="M12.5 6.5V6c0-.83-.67-1.5-1.5-1.5H7.5v-1a1 1 0 0 0-1-1h-5a1 1 0 0 0-1 1V12c0 .83.67 1.5 1.5 1.5l2.3-6.3a1 1 0 0 1 .94-.7H14.5a1 1 0 0 1 .95 1.3l-1.6 4.9a1 1 0 0 1-.95.8H2"/>"#;

/// The small folder of `pack` standing open, its front tipped forward, in an
/// 18-unit box: the filled one, or Minimal's outline.
fn open_folder(pack: IconPack, fill: &str) -> String {
    if pack == IconPack::Minimal {
        return format!(
            r#"<g stroke="{fill}" stroke-width="1.25" stroke-linejoin="round"><path d="M3 13V5.5C3 4.67 3.67 4 4.5 4H7L9 6H12.5C13.33 6 14 6.67 14 7.5V8.25"/><path d="M3 13.1L4.75 9.2C5 8.6 5.5 8.25 6.1 8.25H15.4C16.1 8.25 16.6 8.95 16.3 9.6L14.45 13.6C14.2 14.15 13.7 14.5 13.1 14.5H4.1C3.35 14.5 2.75 13.8 3 13.1Z"/></g>"#
        );
    }
    let color = Rgba::parse(fill).unwrap_or(Rgba::hex(0));
    let paint = |c: Rgba| hex((c.0, c.1, c.2));
    let (back, front) = (paint(folder_back(color)), paint(color.shade(0.035, 1.0)));
    format!(
        r#"<g transform="scale(1.125)"><path fill="{back}" d="M1 3.4C1 2.6 1.6 2 2.4 2H5.3C5.75 2 6.2 2.2 6.5 2.5L7.1 3.1C7.4 3.4 7.75 3.5 8.1 3.5H12.1C12.9 3.5 13.5 4.1 13.5 4.9V12.6C13.5 13.4 12.9 14 12.1 14H2.4C1.6 14 1 13.4 1 12.6Z"/><path fill="{front}" d="M3.4 7.1C3.6 6.45 4.2 6 4.9 6H14.8C15.6 6 16.15 6.75 15.9 7.5L14.2 12.95C14 13.6 13.4 14 12.75 14H2.4C1.75 14 1.3 13.4 1.5 12.8Z"/></g>"#
    )
}

impl EntryArt {
    /// The small folder standing open (#2625); `None` for a file.
    pub fn open_svg(&self) -> Option<String> {
        match self {
            EntryArt::Folder(f) => {
                let badge = (f.badge.as_ref())
                    .map(|(kind, paint)| special_folders::badge_svg(*kind, false, paint));
                let body = open_folder(f.pack, &f.fill);
                let glyph = match f.pack {
                    IconPack::Minimal => RepositoryGlyph::outline(false),
                    _ => RepositoryGlyph::of(false),
                };
                Some(format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="18" height="18" viewBox="0 0 18 18" fill="none">{body}{}{}</svg>"#,
                    badge.unwrap_or_default(),
                    emblem_svg(f.decoration, false, glyph, &f.ink),
                ))
            }
            EntryArt::Catppuccin(c) if c.id == "folder" => c.drawn(CATPPUCCIN_OPEN_FOLDER),
            EntryArt::Pixel(p) if p.picture == pixel::Picture::Folder => pixel::Pixel {
                picture: pixel::Picture::OpenFolder,
                ..*p
            }
            .svg(),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::theme::tokens;

    /// #2625: every pack has an open folder in its closed one's colours,
    /// with what the folder carries, and no file has one.
    #[test]
    fn every_pack_draws_an_open_folder() {
        let t = tokens(true);
        for pack in [
            IconPack::Material,
            IconPack::Classic,
            IconPack::Minimal,
            IconPack::Catppuccin,
            IconPack::Pixel,
        ] {
            for (name, deco) in [
                ("x", FolderDecoration::None),
                ("Downloads", FolderDecoration::None),
                ("x", FolderDecoration::Linked),
                ("x", FolderDecoration::Repository),
            ] {
                let art = EntryArt::of(pack, &t, name, true, deco, false);
                let (closed, open) = (art.svg().unwrap(), art.open_svg().unwrap());
                usvg::Tree::from_str(&open, &usvg::Options::default()).unwrap();
                assert_ne!(open, closed, "{pack:?} {name} {deco:?}");
            }
            let file = EntryArt::of(pack, &t, "a.txt", false, FolderDecoration::None, false);
            assert!(file.open_svg().is_none(), "{pack:?}");
        }
    }
}

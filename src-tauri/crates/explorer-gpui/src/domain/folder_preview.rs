//! Folder previews in Tiles (#146, `FolderThumbnail.svelte`): at the Large
//! and Extra Large tile sizes a folder holding images shows up to three of
//! them tucked into its folder glyph. The platform picks the images
//! (`explorer_platform::thumbnails::get_folder_preview`); this module holds
//! the glyph's two layers, where the photos sit, and which folders keep a
//! watch for their preview. Pure.

use crate::domain::file_icons::{FolderDecoration, RepositoryGlyph, FOLDER_BACK};
use crate::domain::thumbnails::ThumbKey;

/// How a preview folder is painted (`FolderThumbnail.svelte`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PreviewPaint {
    /// `.outlined-folder` (Minimal, Catppuccin): both panels stroked in the
    /// folder colour, the front flap on the window background, no lip.
    pub outline: bool,
    /// `--icon-folder`: the Git colour for a repository.
    pub folder: String,
    /// The filled back panel: the folder colour toward black
    /// ([`BACK_SHADE`]).
    pub shade: String,
    /// `--background-solid`: the outlined front flap's fill.
    pub surface: String,
    pub decoration: FolderDecoration,
    /// The repository glyph's ink: knocked out of a filled flap, the Git
    /// colour on an outlined one.
    pub glyph: String,
    /// The link arrow's colour.
    pub arrow: String,
}

const OUTLINE: f32 = 1.5;

fn layer(body: String) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 48 48" fill="none">{body}</svg>"#
    )
}

/// The folder glyph behind the photos: its tab and body, the same
/// silhouette as the large folder icon (`folder_svg`), so a preview folder
/// is exactly as big as a plain one (#148).
pub fn back_layer_svg(p: &PreviewPaint) -> String {
    layer(if p.outline {
        format!(
            r#"<path d="{FOLDER_BACK}" stroke="{}" stroke-width="{OUTLINE}"/>"#,
            p.folder
        )
    } else {
        format!(r#"<path d="{FOLDER_BACK}" fill="{}"/>"#, p.shade)
    })
}

/// The front flap over the photos' lower edge, so they read as inside the
/// folder's pocket: a light lip when filled, then the folder's link arrow
/// or repository glyph (`FolderDecoration`, thumbnail surface).
pub fn front_layer_svg(p: &PreviewPaint) -> String {
    const FLAP: &str = "M2 37.5H46V41.25C46 43.3 44.66 45 43 45H5C3.34 45 2 43.3 2 41.25V37.5Z";
    let mut body = if p.outline {
        format!(
            r#"<path d="{FLAP}" fill="{}" stroke="{}" stroke-width="{OUTLINE}"/>"#,
            p.surface, p.folder
        )
    } else {
        format!(
            r##"<path d="{FLAP}" fill="{}"/><path d="M2 37.5H46V39H2V37.5Z" fill="#fff" fill-opacity="0.35"/>"##,
            p.folder
        )
    };
    match p.decoration {
        FolderDecoration::None => {}
        FolderDecoration::Linked => body.push_str(&format!(
            r#"<path d="M18 34L30 22M30 22H21M30 22V31" stroke="{}" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/>"#,
            p.arrow
        )),
        FolderDecoration::Repository => body.push_str(&RepositoryGlyph::thumbnail().svg(&p.glyph)),
    }
    layer(body)
}

/// The back panel's colour: the folder colour 18% toward black
/// (`color-mix(in srgb, var(--icon-folder) 82%, #000)`).
pub const BACK_SHADE: f32 = 82.0;

/// One photo's square in a `size`-px preview.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhotoBox {
    pub left: f32,
    pub top: f32,
    pub side: f32,
}

/// Where the photos sit, drawn back to front: the second and third images
/// fanned behind (left, then right), the first in front, centred. Fractions
/// are the WebView's (`.front-photo`, `.back-photo`). GPUI cannot rotate an
/// element, so the back pair sits upright.
pub fn photo_boxes(size: f32, images: usize) -> Vec<(usize, PhotoBox)> {
    let front = (size * 0.68).round();
    let back = (size * 0.6).round();
    let mut out = Vec::new();
    if images > 1 {
        out.push((
            1,
            PhotoBox {
                left: size * 0.06,
                top: size * 0.25,
                side: back,
            },
        ));
    }
    if images > 2 {
        out.push((
            2,
            PhotoBox {
                left: size - size * 0.06 - back,
                top: size * 0.25,
                side: back,
            },
        ));
    }
    if images > 0 {
        out.push((
            0,
            PhotoBox {
                left: (size - front) / 2.0,
                top: size * 0.21,
                side: front,
            },
        ));
    }
    out
}

/// A folder's preview: its images with their content versions, so a
/// rewritten image gets a fresh thumbnail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewImage {
    /// Wire path.
    pub path: String,
    /// As [`ThumbKey::version`].
    pub version: (Option<i64>, u32, u64),
}

impl PreviewImage {
    pub fn key(&self, size: crate::domain::thumbnails::TileSize) -> ThumbKey {
        ThumbKey {
            path: self.path.clone(),
            version: self.version,
            size,
        }
    }
}

/// The folders that keep a preview watch after a frame drew `drawn` (in
/// draw order, possibly repeated), oldest first. `held` is the folders
/// watched now, oldest first; at most `cap` are kept.
///
/// `FolderThumbnail.svelte` watches each visible folder tile. A drawn
/// folder that holds a watch always keeps it, so the set settles however
/// many folders a frame shows: past `cap` the extra drawn folders go
/// unwatched (they refresh with their listing) instead of evicting a
/// folder still on screen, which would register again at the next frame
/// and never settle. Off-screen folders keep the room the drawn ones leave,
/// the most recently drawn first.
pub fn preview_watch_set<K: PartialEq + Clone>(held: &[K], drawn: &[K], cap: usize) -> Vec<K> {
    let mut on_screen: Vec<&K> = Vec::new();
    for folder in drawn {
        if !on_screen.contains(&folder) {
            on_screen.push(folder);
        }
    }
    let already = on_screen.iter().filter(|f| held.contains(f)).count();
    let mut room_new = cap.saturating_sub(already);
    let mut kept: Vec<K> = Vec::new();
    for folder in on_screen.iter().copied() {
        if kept.len() == cap {
            break;
        }
        if held.contains(folder) {
            kept.push(folder.clone());
        } else if room_new > 0 {
            room_new -= 1;
            kept.push(folder.clone());
        }
    }
    let off_screen: Vec<&K> = held.iter().filter(|f| !kept.contains(f)).collect();
    let room_off = cap - kept.len();
    off_screen[off_screen.len().saturating_sub(room_off)..]
        .iter()
        .map(|f| (*f).clone())
        .chain(kept)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photos_fan_behind_a_centred_front_photo_inside_the_square() {
        let boxes = photo_boxes(96.0, 3);
        let order: Vec<usize> = boxes.iter().map(|(i, _)| *i).collect();
        assert_eq!(order, [1, 2, 0], "drawn back to front");
        let front = boxes[2].1;
        assert_eq!(front.side, 65.0);
        assert!(
            (front.left + front.side / 2.0 - 48.0).abs() < 0.01,
            "centred"
        );
        for (_, b) in &boxes {
            assert!(b.left >= 0.0 && b.top >= 0.0);
            assert!(b.left + b.side <= 96.0 && b.top + b.side <= 96.0 + 1.0);
        }
        assert!(boxes[0].1.left < boxes[1].1.left, "left one, then right");
        assert_eq!(photo_boxes(128.0, 1).len(), 1);
        assert_eq!(photo_boxes(128.0, 2).len(), 2);
        assert!(photo_boxes(128.0, 0).is_empty());
        assert_eq!(photo_boxes(128.0, 9).len(), 3, "at most three");
    }

    #[test]
    fn the_layers_share_the_large_folder_icons_frame() {
        for outline in [false, true] {
            let paint = PreviewPaint {
                outline,
                folder: "#e8a800".into(),
                shade: "#be8a00".into(),
                surface: "#ffffff".into(),
                decoration: FolderDecoration::None,
                glyph: "#ffffff".into(),
                arrow: "#ffffff".into(),
            };
            for svg in [back_layer_svg(&paint), front_layer_svg(&paint)] {
                assert!(svg.contains(r#"viewBox="0 0 48 48""#));
            }
            assert!(back_layer_svg(&paint).contains(FOLDER_BACK));
        }
    }

    /// The thumbnail's glyph lies on the flap (`repositoryEmblemBounds`):
    /// turned, inside the flap's band and clear of the photos above it.
    #[test]
    fn the_thumbnail_glyph_lies_on_the_front_flap() {
        let g = RepositoryGlyph::thumbnail();
        let nodes = g.nodes();
        for (x, y, r) in nodes {
            assert!(y - r >= 37.5 && y + r <= 45.0, "{nodes:?}");
            assert!(x - r >= 2.0 && x + r <= 46.0, "{nodes:?}");
        }
        // Turned: the trunk lies along x, not y.
        assert!((nodes[0].1 - nodes[1].1).abs() < 0.01, "{nodes:?}");
    }

    fn names(range: std::ops::Range<usize>) -> Vec<String> {
        range.map(|i| format!("f{i:02}")).collect()
    }

    fn same_set(a: &[String], b: &[String]) -> bool {
        a.len() == b.len() && a.iter().all(|x| b.contains(x))
    }

    #[test]
    fn more_folders_on_screen_than_the_cap_settle_after_one_frame() {
        let drawn = names(0..16);
        let first = preview_watch_set(&[], &drawn, 12);
        assert_eq!(first, names(0..12), "the first twelve drawn");
        // Every later frame of the same screen keeps exactly that set: no
        // folder on screen is evicted for another, so nothing registers.
        let mut held = first.clone();
        for _ in 0..5 {
            held = preview_watch_set(&held, &drawn, 12);
            assert!(same_set(&held, &first), "{held:?}");
        }
    }

    #[test]
    fn a_folder_still_on_screen_is_never_dropped_for_a_new_one() {
        let held = names(0..12);
        // Scrolled one row up: f20..f23 appear first in draw order, f08..f11
        // left the screen.
        let drawn: Vec<String> = names(20..24).into_iter().chain(names(0..8)).collect();
        let next = preview_watch_set(&held, &drawn, 12);
        assert_eq!(next.len(), 12);
        for f in names(0..8) {
            assert!(next.contains(&f), "{f} is still on screen: {next:?}");
        }
        for f in names(20..24) {
            assert!(next.contains(&f), "{f} took an off-screen folder's room");
        }
        // Scrolled so far that more than the cap is new: the held ones on
        // screen stay, the new ones fill only what is left.
        let drawn: Vec<String> = names(30..50).into_iter().chain(names(0..4)).collect();
        let next = preview_watch_set(&held, &drawn, 12);
        assert_eq!(next.len(), 12);
        for f in names(0..4) {
            assert!(next.contains(&f));
        }
        assert_eq!(next.iter().filter(|f| f.as_str() >= "f30").count(), 8);
    }

    #[test]
    fn off_screen_folders_keep_the_room_left_most_recent_first() {
        let held = names(0..6);
        let next = preview_watch_set(&held, &names(10..14), 8);
        assert_eq!(
            next,
            ["f02", "f03", "f04", "f05", "f10", "f11", "f12", "f13"].map(String::from),
            "the oldest off-screen folders go first; drawn ones are newest"
        );
        // A frame that draws no preview keeps what fits.
        assert_eq!(preview_watch_set(&held, &[], 4), names(2..6));
        assert_eq!(preview_watch_set(&held, &[], 10), held);
    }

    #[test]
    fn repeated_draws_and_a_zero_cap_are_handled() {
        let drawn: Vec<String> = ["a", "b", "a", "b", "c"].map(String::from).to_vec();
        assert_eq!(
            preview_watch_set(&[], &drawn, 12),
            ["a", "b", "c"].map(String::from)
        );
        assert!(preview_watch_set(&names(0..3), &drawn, 0).is_empty());
        // A held set past a lowered cap shrinks to it, keeping what is drawn.
        let next = preview_watch_set(&names(0..10), &names(5..10), 3);
        assert_eq!(next, names(5..8));
    }
}

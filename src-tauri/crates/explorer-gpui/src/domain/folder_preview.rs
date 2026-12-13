//! Folder previews in Tiles (#146, `FolderThumbnail.svelte`): at the Large
//! and Extra Large tile sizes a folder holding images shows up to three of
//! them tucked into its folder glyph. The platform picks the images
//! (`explorer_platform::thumbnails::get_folder_preview`); this module holds
//! the glyph's two layers and where the photos sit. Pure.

use crate::domain::file_icons::{emblem_svg, FolderDecoration, RepositoryGlyph};
use crate::domain::thumbnails::ThumbKey;

/// The folder glyph behind the photos: its tab and body, the same
/// silhouette as the large folder icon (`folder_svg`), so a preview folder
/// is exactly as big as a plain one (#148).
pub fn back_layer_svg(fill: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 48 48" fill="none"><path d="M2 10C2 7.2 3.79 5 6 5H14.34C15.4 5 16.42 5.5 17.17 6.5L20 10H42C44.21 10 46 12.2 46 15V38.75C46 41.5 44.21 43.75 42 43.75H6C3.79 43.75 2 41.5 2 38.75V10Z" fill="{fill}"/></svg>"#
    )
}

/// The front flap over the photos' lower edge, with its light lip, so they
/// read as inside the folder's pocket, and the folder's emblem
/// (`FolderDecoration surface="thumbnail"`): a link's arrow over the
/// photos, or a repository's branch glyph on its side across the flap,
/// knocked out in `knockout`.
pub fn front_layer_svg(fill: &str, decoration: FolderDecoration, knockout: &str) -> String {
    let emblem = emblem_svg(decoration, true, RepositoryGlyph::thumbnail(), knockout);
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 48 48" fill="none"><path d="M2 37.5H46V41.25C46 43.3 44.66 45 43 45H5C3.34 45 2 43.3 2 41.25V37.5Z" fill="{fill}"/><path d="M2 37.5H46V39H2V37.5Z" fill="#fff" fill-opacity="0.35"/>{emblem}</svg>"##
    )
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
        for svg in [
            back_layer_svg("#e8a800"),
            front_layer_svg("#e8a800", FolderDecoration::None, "#fff"),
        ] {
            assert!(svg.contains(r#"viewBox="0 0 48 48""#));
            assert!(svg.contains("#e8a800"));
        }
    }
}

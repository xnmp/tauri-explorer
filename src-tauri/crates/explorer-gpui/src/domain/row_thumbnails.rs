//! Row thumbnails in Details and List (#1465, `domain/row-thumbnails.ts`):
//! the opt-in `rowThumbnails` setting swaps each drawn row's 16px icon for a
//! 48px thumbnail box and grows every row to one fixed, taller height, so
//! the virtual lists, the keyboard cursor, marquee hit-testing and the
//! Details columns keep working from a single number. Pure.

use crate::domain::list_flow;
use crate::domain::thumbnails::{self, TileSize};

/// The thumbnail box in a row, in CSS px.
pub const ROW_THUMBNAIL_SIZE: f32 = 48.0;
/// The backend size and quality match the Tiles `small` tier (also 48px),
/// so a thumbnail made for either view is a cache hit in the other.
pub const ROW_THUMBNAIL_TILE: TileSize = thumbnails::SMALL;

/// The Details row (`layout.svelte.ts`'s default `rowHeight`).
pub const DETAILS_ROW: f32 = 32.0;
/// A Details row with thumbnails: the 48px box, 4px padding each side and
/// the 1px borders.
pub const DETAILS_THUMBNAIL_ROW: f32 = ROW_THUMBNAIL_SIZE + 10.0;
/// A List slot with thumbnails (classic and column flow): a 58px entry in a
/// 62px slot. Without them, a 26px entry in a 30px slot (22px in 26px under
/// Compact density, #1878).
pub const LIST_THUMBNAIL_SLOT: f32 = ROW_THUMBNAIL_SIZE + 14.0;
pub const COMPACT_LIST_SLOT: f32 = 26.0;
/// The vertical space round a List entry inside its slot (2px each side).
pub const LIST_ENTRY_INSET: f32 = 4.0;
/// The icon box of a row without thumbnails (`.icon`: 22px, a 16px glyph).
pub const ICON_BOX: f32 = 22.0;
pub const ICON_GLYPH: f32 = 16.0;
/// A List entry's icon box (`ListView.svelte` / `ListColumnsView.svelte`
/// `.list-icon`: 16px, `auto` with a thumbnail) and its gap to the name
/// (`.list-entry { gap: 8px }`); Details' `.icon` box is 22px with a 10px gap.
pub const LIST_ICON_BOX: f32 = 16.0;
pub const LIST_ICON_GAP: f32 = 8.0;
/// A List name's line (`.name-list` on the body's 1.5 at 13px).
pub const LIST_NAME_LINE: f32 = 19.5;
pub const DETAILS_ICON_GAP: f32 = 10.0;

/// The row geometry Details and List lay out with, for one setting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowMetrics {
    /// Rows draw a thumbnail box instead of the small icon.
    pub thumbnails: bool,
    /// Every Details row's height (entries, Loading/Empty rows, the new
    /// item row): the virtual list's pitch.
    pub details_row: f32,
    /// A List slot's height: the column flow's and the classic grid's pitch.
    pub list_slot: f32,
    /// A List entry's height inside its slot.
    pub list_entry: f32,
    /// A classic List entry's height (`ListView.svelte`'s `.list-item`):
    /// sized by its content at its slot's top (`.list-row { align-items:
    /// start }`), so the name's line sets it where no thumbnail does
    /// (29.5px in a 30px slot, 25.5 in 26 under Compact; headless WebKit).
    pub list_classic_entry: f32,
    /// The icon box beside a row's name.
    pub icon_box: f32,
    /// The file icon's size inside that box (folders and files without a
    /// thumbnail fill the box).
    pub icon_glyph: f32,
}

impl RowMetrics {
    /// `detailsRowHeight` and `listRowHeight` at the default layout.
    pub const fn new(thumbnails: bool) -> Self {
        Self::for_layout(thumbnails, DETAILS_ROW, false)
    }

    /// `detailsRowHeight` and `listRowHeight` for the active layout's
    /// `--layout-row-height` and Compact density (`layoutStore`, #1878).
    pub const fn for_layout(thumbnails: bool, row_height: f32, compact: bool) -> Self {
        let list_slot = if thumbnails {
            LIST_THUMBNAIL_SLOT
        } else if compact {
            COMPACT_LIST_SLOT
        } else {
            list_flow::SLOT
        };
        Self {
            thumbnails,
            // A taller layout row stays when thumbnails need less
            // (`detailsRowHeight`).
            details_row: if thumbnails && row_height < DETAILS_THUMBNAIL_ROW {
                DETAILS_THUMBNAIL_ROW
            } else {
                row_height
            },
            list_slot,
            list_entry: list_slot - LIST_ENTRY_INSET,
            list_classic_entry: if thumbnails {
                list_slot - LIST_ENTRY_INSET
            } else {
                list_slot - LIST_ENTRY_INSET - LIST_ICON_BOX + LIST_NAME_LINE
            },
            icon_box: if thumbnails {
                ROW_THUMBNAIL_SIZE
            } else {
                ICON_BOX
            },
            icon_glyph: if thumbnails {
                ROW_THUMBNAIL_SIZE
            } else {
                ICON_GLYPH
            },
        }
    }
}

impl Default for RowMetrics {
    fn default() -> Self {
        Self::new(false)
    }
}

/// Whether a row asks for a thumbnail (`rowThumbnailKind`): images, and
/// videos (a frame) and audio (its cover art); folders and other files
/// keep their icon at the box size.
pub fn wants_thumbnail(name: &str, is_dir: bool) -> bool {
    thumbnails::wants_thumbnail(name, is_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnails_grow_every_row_to_one_fixed_height() {
        let off = RowMetrics::new(false);
        assert_eq!(
            (off.details_row, off.list_slot, off.list_entry, off.icon_box),
            (32.0, 30.0, 26.0, 22.0)
        );
        let on = RowMetrics::new(true);
        assert_eq!(
            (on.details_row, on.list_slot, on.list_entry, on.icon_box),
            (58.0, 62.0, 58.0, 48.0)
        );
        assert_eq!(on.icon_glyph, on.icon_box, "icons fill the thumbnail box");
        // Classic List: the name's line, or the thumbnail, plus 4px
        // padding and 1px borders (headless WebKit: 29.5, 58; Compact 25.5).
        assert_eq!(
            (off.list_classic_entry, on.list_classic_entry),
            (29.5, 58.0)
        );
        assert_eq!(
            RowMetrics::for_layout(false, 22.0, true).list_classic_entry,
            25.5
        );
        assert_eq!(ROW_THUMBNAIL_TILE.display as f32, ROW_THUMBNAIL_SIZE);
        assert_eq!(RowMetrics::default(), off);
    }

    #[test]
    fn images_and_media_files_ask_for_a_thumbnail() {
        assert!(wants_thumbnail("photo.JPG", false));
        assert!(wants_thumbnail("shot.png", false));
        assert!(wants_thumbnail("clip.mp4", false), "a video frame");
        assert!(wants_thumbnail("song.mp3", false), "cover art");
        assert!(!wants_thumbnail("vacation", true));
        assert!(
            !wants_thumbnail("album.png", true),
            "a folder named like an image"
        );
        assert!(!wants_thumbnail("notes.txt", false));
        assert!(!wants_thumbnail("", false));
    }
}

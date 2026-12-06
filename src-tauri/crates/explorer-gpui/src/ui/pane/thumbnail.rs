//! A file's thumbnail in its icon box (`ThumbnailImage.svelte`): Tiles draw
//! it in the tile's icon square, and Details and List rows in their 48px box
//! while row thumbnails are on (`RowThumbnail.svelte`, #1465). The bitmap is
//! the window-wide cache's (`ui::thumbnails`), keyed by the file's content
//! version, so a re-laid-out or re-created row finds it again.

use gpui_kit::*;

use super::{PaneView, RowTexts};
use crate::domain::row_thumbnails::{self, ROW_THUMBNAIL_TILE};
use crate::domain::thumbnails::{ThumbKey, TileSize};
use crate::ui::theme::Tokens;

impl PaneView {
    /// The thumbnail of the entry at `pos`, `size.display` px square, made
    /// at `size.generate`: cropped to the square (`object-fit: cover`) with the small
    /// radius on the subtle fill, addressable as `(id, pos)`. `None` draws
    /// the entry's icon: still loading, or no thumbnail could be made.
    pub(super) fn thumbnail_image(
        &self,
        pos: usize,
        texts: &RowTexts,
        size: TileSize,
        id: &'static str,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let row = self.state.row(pos)?;
        let key = ThumbKey {
            path: texts.path.clone(),
            version: (row.mtime_secs(), row.mtime_subsec_nanos(), row.size()),
            size,
        };
        let image = crate::ui::thumbnails::request(&key, cx.entity_id(), cx)?;
        Some(
            div()
                .id((id, pos))
                .test_support()
                .size(tk.px(size.display as f32))
                .flex_none()
                // `.thumbnail-container`: `border-radius: var(--radius-sm)`.
                // A div's content mask is rectangular, so the image rounds
                // its own corners.
                .rounded(tk.px(crate::ui::settings::RADIUS_SM))
                .bg(tk.c(|t| t.hover.over(t.card)))
                .child(
                    img(ImageSource::Render(image))
                        .size_full()
                        .rounded(tk.px(crate::ui::settings::RADIUS_SM))
                        .object_fit(ObjectFit::Cover),
                )
                .into_any_element(),
        )
    }

    /// A Details or List row's thumbnail while row thumbnails are on: only
    /// image files ask, and only while their row is drawn.
    pub(super) fn row_thumbnail(
        &self,
        pos: usize,
        texts: &RowTexts,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.state.row_metrics.thumbnails
            || !row_thumbnails::wants_thumbnail(&texts.name, texts.is_dir)
        {
            return None;
        }
        self.thumbnail_image(pos, texts, ROW_THUMBNAIL_TILE, "row-thumb", tk, cx)
    }
}

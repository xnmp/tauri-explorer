//! A file's thumbnail in its icon box (`ThumbnailImage.svelte`): Tiles draw
//! it in the tile's icon square, and Details and List rows in their 48px box
//! while row thumbnails are on (`RowThumbnail.svelte`, #1465). Large and
//! Extra Large folder tiles composite their images into the folder glyph
//! (`FolderThumbnail.svelte`). The bitmap is
//! the window-wide cache's (`ui::thumbnails`), keyed by the file's content
//! version, so a re-laid-out or re-created row finds it again.

use std::cell::RefCell;

use futures::StreamExt as _;
use gpui_kit::*;

use super::{PaneView, RowTexts};
use crate::domain::folder_preview;
use crate::domain::lazy_cache::Lookup;
use crate::domain::row_thumbnails::{self, ROW_THUMBNAIL_TILE};
use crate::domain::theme::Rgba;
use crate::domain::thumbnails::{ThumbKey, TileSize};
use crate::ui::app_state::AppState;
use crate::ui::icons::{artwork_image, rgb_hex, Artwork};
use crate::ui::theme::Tokens;
use crate::ui::watch_slot::WatchSlot;

/// Most folder previews watched at once per pane. `NotifyWatcher` makes one
/// watcher (an inotify instance and two threads) per folder, and Linux allows
/// 128 instances per user by default, so this stays small until the watches
/// share one watcher; a folder past the cap refreshes with its listing.
const MAX_PREVIEW_WATCHES: usize = 12;

/// Watches on folders whose tile previews are drawn
/// (`FolderThumbnail.svelte` keeps one per visible folder tile): a photo
/// rewritten in place, or a first image added, changes nothing the parent's
/// listing shows, so the folder itself is watched. Bounded, oldest dropped,
/// and only folders of the listed folder are kept.
#[derive(Default)]
pub(super) struct PreviewWatches {
    entries: RefCell<Vec<(String, WatchSlot)>>,
}

impl PaneView {
    /// Starts watching `folder` (a child of the listed folder) for its
    /// preview, if not already.
    fn watch_preview_folder(&self, folder: &str, cx: &mut Context<Self>) {
        let listed = self.state.path().to_string();
        let mut entries = self.preview_watches.entries.borrow_mut();
        // A refused watch is asked for again at the folder's next draw.
        entries.retain(|(p, slot)| {
            crate::domain::paths::parent(p).as_deref() == Some(&listed) && !slot.refused()
        });
        if let Some(i) = entries.iter().position(|(p, _)| p == folder) {
            let entry = entries.remove(i);
            entries.push(entry);
            return;
        }
        // Registered off the UI thread (PV-a2-W1): this runs while the
        // tile draws, and a hung mount must not freeze it.
        let pending = AppState::get(cx)
            .watcher
            .registration(&crate::domain::wire::native(folder));
        let registration = AppState::spawn_registration(cx, pending);
        let path = folder.to_string();
        let slot = WatchSlot::new(registration, |reg| {
            cx.spawn(async move |_, cx| {
                // Landed: a new epoch, so the preview is read again
                // (`watch_slot::landed`).
                let Some((_guard, mut changes, ())) = reg
                    .watch(|| {
                        cx.update(|cx| {
                            crate::ui::resolutions::contents_changed([path.as_str()], cx)
                        })
                    })
                    .await
                else {
                    return;
                };
                while changes.next().await.is_some() {
                    while changes.try_recv().is_ok() {}
                    // A new epoch for the folder: its preview is read again.
                    // Dropping the watch ends the stream, and this task with it.
                    cx.update(|cx| crate::ui::resolutions::contents_changed([path.as_str()], cx));
                }
            })
        });
        entries.push((folder.to_string(), slot));
        if entries.len() > MAX_PREVIEW_WATCHES {
            drop(entries.remove(0));
        }
    }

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
                .child(cover_image(
                    image,
                    size.display as f32,
                    crate::ui::settings::RADIUS_SM,
                    ("thumb-img", pos),
                    tk,
                ))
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

impl PaneView {
    /// A folder tile's preview at the Large and Extra Large sizes
    /// (`FolderThumbnail.svelte`, #146): up to three of its images tucked
    /// into the folder glyph, between its back panel and front flap. `None`
    /// keeps the plain folder icon: a smaller size, a folder without images,
    /// or the preview not read yet.
    pub(super) fn folder_preview(
        &self,
        pos: usize,
        texts: &RowTexts,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let layout = self.state.tile_layout;
        if !texts.is_dir || !layout.show_folder_thumbnails {
            return None;
        }
        let row = self.state.row(pos)?;
        self.watch_preview_folder(&texts.path, cx);
        // Read again when the folder's listed version changes, when this
        // app changes what is inside it, or when its watch reports a change.
        let key = crate::ui::resolutions::empty_key(
            texts.path.clone(),
            false,
            (row.mtime_secs(), row.mtime_subsec_nanos()),
            cx,
        );
        let images = match crate::ui::resolutions::folder_preview(&key, cx.entity_id(), cx) {
            Lookup::Ready(images) if !images.is_empty() => images,
            _ => return None,
        };
        let side = layout.icon();
        // A repository folder takes the Git badge colour, as its icon does.
        let base = if texts.is_git {
            tk.t.git_badge
        } else {
            tk.t.folder
        };
        let front = rgb_hex(base);
        let back = rgb_hex(base.mix(Rgba(0, 0, 0, 255), folder_preview::BACK_SHADE));
        let logical = (side * tk.scale).round();
        let path = texts.path.clone();
        let layer = |name: &str, svg: String, fill: &str| {
            div()
                .id(SharedString::from(format!("folder-{name}-{path}")))
                .test_support()
                .absolute()
                .top_0()
                .left_0()
                .size(tk.px(side))
                .child(artwork_image(
                    Artwork::Markup {
                        key: format!("folder-preview-{name}:{fill}"),
                        svg,
                    },
                    logical,
                ))
        };
        let photos: Vec<AnyElement> = folder_preview::photo_boxes(side, images.len())
            .into_iter()
            .map(|(i, b)| {
                let image =
                    crate::ui::thumbnails::request(&images[i].key(layout.tile), cx.entity_id(), cx);
                div()
                    .id(SharedString::from(format!("folder-photo-{path}-{i}")))
                    .test_support()
                    .absolute()
                    .left(tk.px(b.left))
                    .top(tk.px(b.top))
                    .size(tk.px(b.side))
                    .rounded(tk.px(2.))
                    .bg(tk.c(|t| t.hover.over(t.card)))
                    .shadow_sm()
                    .children(image.map(|image| {
                        cover_image(
                            image,
                            b.side,
                            2.,
                            SharedString::from(format!("thumb-img-folder-{path}-{i}")),
                            tk,
                        )
                    }))
                    .into_any_element()
            })
            .collect();
        Some(
            div()
                .id(SharedString::from(format!("folder-thumb-{path}")))
                .test_support()
                .relative()
                .flex_none()
                .size(tk.px(side))
                .child(layer("back", folder_preview::back_layer_svg(&back), &back))
                .children(photos)
                .child(layer(
                    "front",
                    folder_preview::front_layer_svg(&front),
                    &front,
                ))
                .into_any_element(),
        )
    }
}

/// `object-fit: cover` in an `overflow: hidden` square of `side` design
/// px: the picture fills the square and is cropped to it, whatever its
/// aspect. `img` adopts the bitmap's aspect ratio as its layout's unless
/// one is set, and Taffy lets that ratio size the element past even
/// explicit sides, so a portrait photo grew past its square and down over
/// the tile's label (parity report, #2022). A square aspect ratio stops
/// that; the clip keeps any rounding inside the frame.
fn cover_image(
    image: std::sync::Arc<gpui_kit::RenderImage>,
    side: f32,
    radius: f32,
    id: impl Into<gpui_kit::ElementId>,
    tk: &Tokens,
) -> AnyElement {
    div()
        .size(tk.px(side))
        .flex_none()
        .overflow_hidden()
        .rounded(tk.px(radius))
        .child(
            img(ImageSource::Render(image))
                .size(tk.px(side))
                .aspect_ratio(1.0)
                .rounded(tk.px(radius))
                .object_fit(ObjectFit::Cover)
                .id(id)
                .test_support(),
        )
        .into_any_element()
}

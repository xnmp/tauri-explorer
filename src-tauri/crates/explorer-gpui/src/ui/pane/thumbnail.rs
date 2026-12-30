//! A file's thumbnail in its icon box (`ThumbnailImage.svelte`): Tiles draw
//! it in the tile's icon square, and Details and List rows in their 48px box
//! while row thumbnails are on (`RowThumbnail.svelte`, #1465). Large and
//! Extra Large folder tiles composite their images into the folder glyph
//! (`FolderThumbnail.svelte`). The bitmap is
//! the window-wide cache's (`ui::thumbnails`), keyed by the file's content
//! version, so a re-laid-out or re-created row finds it again.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use futures::StreamExt as _;
use gpui_kit::*;

use super::{PaneView, RowTexts};
use crate::domain::file_icons::{FolderDecoration, IconPack};
use crate::domain::folder_preview::{self, PreviewPaint};
use crate::domain::lazy_cache::Lookup;
use crate::domain::row_thumbnails::{self, ROW_THUMBNAIL_TILE};
use crate::domain::theme::Rgba;
use crate::domain::thumbnails::{ThumbForm, ThumbKey, TileSize};
use crate::ui::app_state::AppState;
use crate::ui::icons::{artwork_image, rgb_hex, Artwork};
use crate::ui::theme::Tokens;
use crate::ui::watch_slot::WatchSlot;

/// A folder's version as its parent lists it (modified seconds, nanos):
/// part of its preview's cache key.
type Listed = (Option<i64>, u32);
/// The subfolder a folder's images come from, if any; `None` while they are
/// being read.
type Subfolder = Option<Option<String>>;

/// Watches on folders whose tile previews are drawn
/// (`FolderThumbnail.svelte` keeps one per visible folder tile): a photo
/// rewritten in place, or a first image added, changes nothing the parent's
/// listing shows, so the folder itself is watched.
///
/// The set is what the latest frame drew, as the WebView keeps a watch per
/// tile near the viewport with no cap (DV2-R3): a folder on screen keeps
/// its watch, so drawing the same screen again registers nothing
/// (`docs/lessons/2022-gpui-preview-watch-thrash.md`), and one that left
/// the screen lets go of its watch. Only folders of the listed folder are
/// kept.
///
/// One the platform refused (inotify out of watches, say) stays in the set,
/// so it is not asked for again at every frame that draws it, only once the
/// pane's listing reloads ([`PreviewWatches::listing_reloaded`]).
#[derive(Default)]
pub(super) struct PreviewWatches {
    watches: BTreeMap<String, PreviewWatch>,
    /// Folders drawn since the set last followed the frames, at the version
    /// last listed.
    drawn: RefCell<BTreeMap<String, (Listed, Subfolder)>>,
}

impl PreviewWatches {
    /// The listing reloaded: refused folders are asked for again.
    pub(super) fn listing_reloaded(&mut self) {
        self.watches.retain(|_, watch| !watch.slot.refused());
    }
}

struct PreviewWatch {
    /// The folder's listed version at its latest draw: its landing compares
    /// the preview cached under it.
    listed: Rc<Cell<Listed>>,
    slot: WatchSlot,
    /// The watch on the subfolder its images come from.
    inner: Option<(String, WatchSlot)>,
}

impl PaneView {
    /// `folder` (a child of the listed folder) drew its preview at listed
    /// version `listed`; once the frame is drawn the watches follow it.
    fn saw_preview_folder(
        &self,
        folder: &str,
        listed: Listed,
        subfolder: Subfolder,
        cx: &mut Context<Self>,
    ) {
        let mut drawn = self.preview_watches.drawn.borrow_mut();
        if drawn.is_empty() {
            let pane = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = pane.update(cx, |pane, cx| pane.follow_preview_frame(cx));
            });
        }
        drawn.insert(folder.to_string(), (listed, subfolder));
    }

    /// Keeps a watch on every folder the frame drew a preview for and lets
    /// go of the rest.
    fn follow_preview_frame(&mut self, cx: &mut Context<Self>) {
        let mut drawn = self.preview_watches.drawn.take();
        let listed = self.state.path().to_string();
        let child = |p: &str| crate::domain::paths::parent(p).as_deref() == Some(listed.as_str());
        drawn.retain(|folder, _| child(folder));
        self.preview_watches.watches.retain(|folder, watch| {
            child(folder) && (drawn.contains_key(folder) || watch.slot.refused())
        });
        for (folder, (version, subfolder)) in drawn {
            let watched = self.preview_watches.watches.remove(&folder);
            let mut watch = watched.unwrap_or_else(|| {
                let listed = Rc::new(Cell::new(version));
                PreviewWatch {
                    slot: self.watch_preview_folder(&folder, &folder, listed.clone(), cx),
                    listed,
                    inner: None,
                }
            });
            watch.listed.set(version);
            let known = watch.inner.as_ref().map(|(inner, _)| inner);
            if subfolder.as_ref().is_some_and(|now| now.as_ref() != known) {
                watch.inner = subfolder.flatten().map(|inner| {
                    let slot = self.watch_preview_folder(&folder, &inner, watch.listed.clone(), cx);
                    (inner, slot)
                });
            }
            self.preview_watches.watches.insert(folder, watch);
        }
    }

    /// Starts watching `dir`, which is `folder` or its subfolder, for the
    /// preview of `folder`.
    fn watch_preview_folder(
        &self,
        folder: &str,
        dir: &str,
        drawn: Rc<Cell<Listed>>,
        cx: &mut Context<Self>,
    ) -> WatchSlot {
        // Registered off the UI thread (PV-a2-W1): a hung mount must not
        // freeze the window.
        let pending = AppState::get(cx)
            .watcher
            .preview_registration(&crate::domain::wire::native(dir));
        let registration = AppState::spawn_registration(cx, pending);
        let path = folder.to_string();
        WatchSlot::new(registration, |reg| {
            cx.spawn(async move |pane, cx| {
                let Some((_guard, mut changes)) = reg.watch().await else {
                    return;
                };
                // Landed: a change before it went unheard, so the folder is
                // read again. Only an answer that differs from what is
                // drawn starts a new epoch, so an unchanged folder costs no
                // repaint. What is drawn is compared, not the folder's
                // modified time, which a filesystem with coarse timestamps
                // (FAT, exFAT, HFS+, SMB) leaves unchanged by an entry added
                // in the listing's own tick: whether the folder is empty
                // (its ghosting, through the platform's emptiness probe)
                // and its preview (a photo rewritten in place).
                let read = cx.update(|cx| {
                    let hidden = pane
                        .read_with(cx, |pane, _| pane.state.show_hidden())
                        .unwrap_or(false);
                    let native = crate::domain::wire::native(&path);
                    let empty = AppState::spawn_blocking(cx, move || {
                        explorer_platform::files::emptiness::directory_is_empty(&native, hidden)
                    });
                    let preview = crate::ui::mutations::tracked(
                        crate::model::thumbnails::folder_preview(path.clone()),
                        cx,
                    );
                    async move { (hidden, empty.await, preview.await) }
                });
                let (hidden, empty, fresh) = read.await;
                cx.update(|cx| {
                    let listed = drawn.get();
                    let shown_empty = crate::ui::resolutions::known_empty(
                        &crate::ui::resolutions::empty_key(path.clone(), hidden, listed, cx),
                        cx,
                    );
                    let key = crate::ui::resolutions::empty_key(path.clone(), false, listed, cx);
                    let shown = crate::ui::resolutions::known_folder_preview(&key, cx);
                    if shown_empty != Some(empty) || shown.as_deref() != Some(&*fresh) {
                        crate::ui::resolutions::contents_changed([path.as_str()], cx);
                    }
                });
                while changes.next().await.is_some() {
                    while changes.try_recv().is_ok() {}
                    // A new epoch for the folder: its preview is read again.
                    // Dropping the watch ends the stream, and this task with it.
                    cx.update(|cx| crate::ui::resolutions::contents_changed([path.as_str()], cx));
                }
            })
        })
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
        let key = self.thumb_key(pos, texts, size)?;
        let viewer = cx.entity_id();
        // `ThumbnailImage.svelte`: a still image loads its micro thumbnail
        // first and draws it pixelated; the full one is asked for once the
        // micro settles (its load warms the full one's cache), then fades
        // in over it, so the box is never blank. A bitmap already in the
        // cache paints at once (#259).
        let micro = (!crate::domain::thumbnails::is_media(&texts.name)).then(|| key.micro());
        let layers = Layers::choose(&key, micro, viewer, cx)?;
        Some(layers.element(size, (id, pos), ("thumb-img", pos), tk))
    }

    /// The thumbnail `key` of the file `name`, covering a `width` by
    /// `height` box with `radius` corners; `None` until there is something to
    /// draw.
    pub(super) fn covering_thumbnail(
        &self,
        key: ThumbKey,
        name: &str,
        (width, height): (f32, f32),
        radius: Pixels,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let viewer = cx.entity_id();
        let micro = (!crate::domain::thumbnails::is_media(name)).then(|| key.micro());
        let layers = Layers::choose(&key, micro, viewer, cx)?;
        let id = ElementId::from(SharedString::from(format!("thumb-{}", key.path)));
        let (width, height) = (tk.px(width), tk.px(height));
        let layers = layers.stack(&id, |image, id| {
            img(ImageSource::Render(image))
                .w(width)
                .h(height)
                .rounded(radius)
                .object_fit(ObjectFit::Cover)
                .id(id)
                .test_support()
                .into_any_element()
        });
        Some(
            div()
                .relative()
                .w(width)
                .h(height)
                .overflow_hidden()
                .children(layers)
                .into_any_element(),
        )
    }

    /// The thumbnail cache's key for the entry at `pos` at `size`: its
    /// content version, so an edit asks again.
    pub(super) fn thumb_key(
        &self,
        pos: usize,
        texts: &RowTexts,
        size: TileSize,
    ) -> Option<ThumbKey> {
        // Recycle Bin rows are no readable files (`trash://<id>`).
        if self.in_bin() {
            return None;
        }
        let row = self.state.row(pos)?;
        Some(ThumbKey {
            path: texts.path.clone(),
            version: (row.mtime_secs(), row.mtime_subsec_nanos(), row.size()),
            size,
            form: ThumbForm::Full,
        })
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
        let preview = self.folder_preview_of(pos, texts, tk, cx)?;
        Some(preview.element("", cx.entity_id(), tk, cx))
    }

    /// The images in the folder at `pos`, once read: again when its listed
    /// version changes, when this app changes what is inside it, or when its
    /// watch reports a change.
    pub(super) fn folder_images(
        &self,
        pos: usize,
        texts: &RowTexts,
        cx: &mut Context<Self>,
    ) -> Option<crate::ui::resolutions::Preview> {
        let row = self.state.row(pos).filter(|_| !self.in_bin())?;
        let listed = (row.mtime_secs(), row.mtime_subsec_nanos());
        let key = crate::ui::resolutions::empty_key(texts.path.clone(), false, listed, cx);
        let images = match crate::ui::resolutions::folder_preview(&key, cx.entity_id(), cx) {
            Lookup::Ready(images) => Some(images),
            Lookup::Pending => None,
        };
        let subfolder = images.as_ref().map(|images| images.subfolder.clone());
        self.saw_preview_folder(&texts.path, listed, subfolder, cx);
        images
    }

    /// What [`Self::folder_preview`] draws, as data a drag ghost can draw
    /// again.
    pub(super) fn folder_preview_of(
        &self,
        pos: usize,
        texts: &RowTexts,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<FolderPreview> {
        let layout = self.state.tile_layout;
        if !texts.is_dir || !layout.show_folder_thumbnails || self.in_bin() {
            return None;
        }
        let images = self.folder_images(pos, texts, cx)?;
        let images = &images.shown;
        if images.is_empty() {
            return None;
        }
        let side = layout.icon();
        let decoration = FolderDecoration::of(texts.is_symlink, texts.is_git);
        let outline = tk.icon_pack.outlines_folders();
        // A repository folder takes the Git badge colour, as its icon does.
        let folder = if decoration == FolderDecoration::Repository {
            tk.t.git_badge
        } else {
            tk.t.folder
        };
        let ink = match decoration {
            FolderDecoration::Repository if outline => tk.t.git_badge,
            FolderDecoration::Repository => tk.t.git_badge_glyph,
            _ => tk.t.icons.link_arrow.unwrap_or(if outline {
                folder
            } else {
                Rgba(255, 255, 255, 255)
            }),
        };
        Some(FolderPreview {
            path: texts.path.clone(),
            side,
            pack: tk.icon_pack,
            paint: PreviewPaint {
                outline,
                folder: rgb_hex(folder),
                shade: rgb_hex(crate::domain::file_icons::folder_back(folder)),
                surface: rgb_hex(tk.t.background),
                decoration,
                ink: rgb_hex(ink),
            },
            photos: folder_preview::photo_boxes(side, images.len())
                .into_iter()
                .map(|(i, b)| {
                    // The back pair (`.back-photo.left`, `.right`) turned.
                    let density = folder_preview::tilt_density(self.device_scale * tk.scale);
                    let tilt = (i > 0).then(|| folder_preview::Tilt::back(i, b, side, density));
                    (i, b, images[i].key(layout.tile, tilt))
                })
                .collect(),
        })
    }
}

/// A folder tile's preview as the tile and a drag ghost of it draw it: the
/// folder glyph's back panel, the photos, the front flap.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FolderPreview {
    path: String,
    pub(super) side: f32,
    /// The pack it is drawn in (`data-icon-theme`).
    pack: IconPack,
    pub(super) paint: PreviewPaint,
    pub(super) photos: Vec<(usize, folder_preview::PhotoBox, ThumbKey)>,
}

impl FolderPreview {
    /// The preview's element. `prefix` starts its element ids, so a drag
    /// ghost's copy is told from the tile's own.
    pub(crate) fn element(
        &self,
        prefix: &str,
        viewer: EntityId,
        tk: &Tokens,
        cx: &mut App,
    ) -> AnyElement {
        let (side, path) = (self.side, &self.path);
        let logical = (side * tk.scale).round();
        let layer = |name: &str, svg: String| {
            div()
                .id(SharedString::from(format!("{prefix}folder-{name}-{path}")))
                .test_support()
                .absolute()
                .top_0()
                .left_0()
                .size(tk.px(side))
                .child(artwork_image(
                    Artwork::Markup {
                        key: format!("folder-preview-{name}:{:?}", self.paint),
                        svg,
                    },
                    logical,
                ))
        };
        let photos: Vec<AnyElement> = self
            .photos
            .iter()
            .map(|(i, b, key)| {
                let layers = Layers::choose(key, Some(key.micro()), viewer, cx);
                let photo = div()
                    .id(SharedString::from(format!(
                        "{prefix}folder-photo-{path}-{i}"
                    )))
                    .test_support()
                    .absolute()
                    .left(tk.px(b.left))
                    .top(tk.px(b.top))
                    .size(tk.px(b.side));
                let img_id = SharedString::from(format!("{prefix}thumb-img-folder-{path}-{i}"));
                if let ThumbForm::Tilted(tilt) = key.form {
                    let Some(layers) = layers else {
                        return photo
                            .child(tilted_photo(tilt, None, img_id, tk))
                            .into_any_element();
                    };
                    let fade_id = ElementId::from(img_id.clone());
                    return photo
                        .children(layers.stack(&fade_id, |image, id| {
                            tilted_photo(tilt, Some(image), id, tk)
                        }))
                        .into_any_element();
                }
                let fade_id = ElementId::from(img_id.clone());
                photo
                    .rounded(tk.radius(2.))
                    .bg(tk.c(|t| t.hover.over(t.card)))
                    .shadow_sm()
                    .children(layers.into_iter().flat_map(|layers| {
                        layers.stack(&fade_id, |image, id| cover_image(image, b.side, 2., id, tk))
                    }))
                    .into_any_element()
            })
            .collect();
        // The pack, the outline and the decoration mark the preview as the
        // WebView's `data-icon-theme`, `.outlined-folder`,
        // `.git-repo-folder` and `.linked-folder` do.
        let marks = [
            Some(format!("icon-{}", self.pack.id())),
            self.paint.outline.then(|| "outlined-folder".to_string()),
            match self.paint.decoration {
                FolderDecoration::None => None,
                FolderDecoration::Linked => Some("linked-folder".to_string()),
                FolderDecoration::Repository => Some("git-repo-folder".to_string()),
            },
        ];
        let art = div()
            .relative()
            .size(tk.px(side))
            .child(layer("back", folder_preview::back_layer_svg(&self.paint)))
            .children(photos)
            .child(layer("front", folder_preview::front_layer_svg(&self.paint)));
        let marked = marks
            .into_iter()
            .flatten()
            .fold(art.into_any_element(), |inner, mark| {
                div()
                    .id(SharedString::from(mark))
                    .test_support()
                    .size(tk.px(side))
                    .child(inner)
                    .into_any_element()
            });
        div()
            .id(SharedString::from(format!("{prefix}folder-thumb-{path}")))
            .test_support()
            .relative()
            .flex_none()
            .size(tk.px(side))
            .child(marked)
            .into_any_element()
    }
}

/// `object-fit: cover` in an `overflow: hidden` square of `side` design
/// px: the picture fills the square and is cropped to it, whatever its
/// aspect. `img` adopts the bitmap's aspect ratio as its layout's unless
/// one is set, and Taffy lets that ratio size the element past even
/// explicit sides, so a portrait photo grew past its square and down over
/// the tile's label (parity report, #2022). A square aspect ratio stops
/// that; the clip keeps any rounding inside the frame.
/// `.thumbnail-container`: the bitmap `size.display` px square on the
/// subtle fill, with the small radius (`border-radius: var(--radius-sm)`).
/// A div's content mask is rectangular, so the image rounds its own
/// corners.
pub(super) fn thumbnail_box(
    image: std::sync::Arc<gpui_kit::RenderImage>,
    size: TileSize,
    id: impl Into<ElementId>,
    img_id: impl Into<ElementId>,
    tk: &Tokens,
) -> AnyElement {
    Layers {
        micro: None,
        full: Some((image, std::time::Duration::ZERO)),
    }
    .element(size, id, img_id, tk)
}

/// `ThumbnailImage.svelte`'s two layers: the pixelated micro thumbnail
/// underneath (`.thumbnail-micro`) and the full one over it, which fades
/// in for 150ms over a micro layer (`.thumbnail-full.loaded`) and is
/// otherwise painted whole.
struct Layers {
    micro: Option<std::sync::Arc<RenderImage>>,
    /// The full bitmap and how long ago it landed.
    full: Option<(std::sync::Arc<RenderImage>, std::time::Duration)>,
}

impl Layers {
    /// What to draw for `key` now, given its `micro` key (none for a
    /// video): `None` while neither layer is ready. A bitmap already in
    /// the cache paints at once (#259).
    fn choose(
        key: &ThumbKey,
        micro: Option<ThumbKey>,
        viewer: EntityId,
        cx: &mut App,
    ) -> Option<Layers> {
        use crate::ui::thumbnails as thumbs;
        Some(match micro {
            Some(micro) if thumbs::settled(key, cx).is_none() => {
                let shown = thumbs::request(&micro, viewer, cx);
                if thumbs::settled(&micro, cx).is_some() {
                    thumbs::request(key, viewer, cx);
                }
                Layers {
                    micro: Some(shown?),
                    full: None,
                }
            }
            micro => {
                let now = cx.background_executor().now();
                let full = thumbs::request_landed(key, viewer, cx)
                    .map(|(image, landed)| (image, now.saturating_duration_since(landed)));
                // The micro layer stays under a full one that just landed,
                // which fades in over it, and in place of one that failed
                // (only `error && !microUrl` draws the icon).
                let under = micro
                    .filter(|_| {
                        full.as_ref()
                            .is_none_or(|(_, since)| *since < crate::ui::motion::THUMBNAIL_FADE)
                    })
                    .and_then(|m| thumbs::settled(&m, cx).flatten());
                if full.is_none() && under.is_none() {
                    return None;
                }
                Layers { micro: under, full }
            }
        })
    }

    /// The layers drawn by `draw(bitmap, element_id)`: the micro one whole at
    /// the bottom under `micro-{base_id}`, the full one over it under
    /// `base_id`, fading in from it.
    fn stack(
        self,
        base_id: &ElementId,
        draw: impl Fn(std::sync::Arc<RenderImage>, ElementId) -> AnyElement,
    ) -> Vec<AnyElement> {
        let faded = self.micro.is_some();
        let micro = self.micro.map(|image| {
            let id = ElementId::from(SharedString::from(format!("micro-{base_id}")));
            draw(image, id)
        });
        let full = self.full.map(|(image, since)| {
            let el = div()
                .absolute()
                .top_0()
                .left_0()
                .child(draw(image, base_id.clone()));
            if faded {
                crate::ui::motion::fade_in_after(
                    el,
                    ElementId::from(SharedString::from(format!("fade-{base_id}"))),
                    crate::ui::motion::THUMBNAIL_FADE,
                    since,
                    crate::domain::easing::ease,
                )
            } else {
                el.into_any_element()
            }
        });
        micro.into_iter().chain(full).collect()
    }

    fn element(
        self,
        size: TileSize,
        id: impl Into<ElementId>,
        img_id: impl Into<ElementId>,
        tk: &Tokens,
    ) -> AnyElement {
        let (side, radius) = (size.display as f32, crate::ui::settings::RADIUS_SM);
        let img_id: ElementId = img_id.into();
        let layers = self.stack(&img_id, |image, id| {
            cover_image(image, side, radius, id, tk)
        });
        div()
            .id(id)
            .test_support()
            .relative()
            .size(tk.px(side))
            .flex_none()
            .rounded(tk.radius(radius))
            .bg(tk.c(|t| t.hover.over(t.card)))
            .children(layers)
            .into_any_element()
    }
}

/// A back photo turned (`folder_preview::Tilt`): its bitmap, which holds
/// the turn, rounding, shadow and opacity, painted upright over the turned
/// bounds centred on the photo's box, as a CSS transform paints outside
/// the box it keeps in layout. While it loads, the placeholder fill turned
/// the same way, so the photo does not straighten and then tip.
fn tilted_photo(
    tilt: folder_preview::Tilt,
    image: Option<std::sync::Arc<RenderImage>>,
    id: impl Into<ElementId>,
    tk: &Tokens,
) -> AnyElement {
    let (extent, side) = (tilt.extent(), tilt.side as f32);
    let frame = div()
        .absolute()
        .left(tk.px((side - extent) / 2.))
        .top(tk.px((side - extent) / 2.))
        .size(tk.px(extent));
    match image {
        Some(image) => frame
            .child(
                img(ImageSource::Render(image))
                    .size(tk.px(extent))
                    .id(id)
                    .test_support(),
            )
            .into_any_element(),
        None => {
            let fill = tk.t.hover.over(tk.t.card);
            let (c, start) = (extent / 2., (extent - side) / 2.);
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {extent} {extent}"><rect x="{start}" y="{start}" width="{side}" height="{side}" rx="2" fill="{}" fill-opacity="{}" transform="rotate({} {c} {c})"/></svg>"#,
                rgb_hex(fill),
                fill.3 as f32 / 255.,
                tilt.degrees,
            );
            frame
                .child(artwork_image(
                    Artwork::Markup {
                        key: format!("folder-photo-loading:{tilt:?}:{fill:?}"),
                        svg,
                    },
                    (extent * tk.scale).round(),
                ))
                .into_any_element()
        }
    }
}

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
        .rounded(tk.radius(radius))
        .child(
            img(ImageSource::Render(image))
                .size(tk.px(side))
                .aspect_ratio(1.0)
                .rounded(tk.radius(radius))
                .object_fit(ObjectFit::Cover)
                .id(id)
                .test_support(),
        )
        .into_any_element()
}

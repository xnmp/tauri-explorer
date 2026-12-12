//! The window-wide tile thumbnail cache (`domain::thumbnails`), holding
//! GPU-ready bitmaps. A tile asks for its key while it is drawn; the load
//! runs on the platform runtime (`model::thumbnails`), and when it lands
//! only the views that asked are notified. Evicted bitmaps leave every
//! window's sprite atlas.

use std::sync::Arc;
use std::time::Instant;

use gpui_kit::{App, EntityId, Global, RenderImage};

use crate::domain::thumbnails::{ThumbCache, ThumbKey};
use crate::model::thumbnails::Bitmap;

#[derive(Default)]
pub struct Thumbnails {
    cache: ThumbCache<Thumb, EntityId>,
}

/// A ready bitmap and when its load landed (the executor's clock): a tile
/// drawn just after fades it in (`ui::motion::thumbnail_in`).
#[derive(Clone)]
pub struct Thumb {
    pub image: Arc<RenderImage>,
    pub landed: Instant,
}

impl Global for Thumbnails {}

/// The bitmap for `key`, or `None` while it loads (or cannot be made), in
/// which case `viewer` is notified when it lands.
pub fn request(key: &ThumbKey, viewer: EntityId, cx: &mut App) -> Option<Thumb> {
    let thumbs = cx.default_global::<Thumbnails>();
    if let Some(image) = thumbs.cache.request(key, viewer, Instant::now()) {
        return Some(image);
    }
    pump(cx);
    None
}

/// The ready bitmaps of `path` (tests).
pub fn ready_for_path(path: &str, cx: &App) -> Vec<Arc<RenderImage>> {
    cx.try_global::<Thumbnails>()
        .map(|t| {
            t.cache
                .ready_for_path(path)
                .into_iter()
                .map(|(_, thumb)| thumb.image.clone())
                .collect()
        })
        .unwrap_or_default()
}

fn render_image(bitmap: Bitmap) -> Option<Arc<RenderImage>> {
    let buffer = image::ImageBuffer::from_raw(bitmap.width, bitmap.height, bitmap.bgra)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
}

/// Starts queued loads up to the concurrency limit.
fn pump(cx: &mut App) {
    let started = cx.default_global::<Thumbnails>().cache.start_loads();
    for key in started {
        let load = crate::model::thumbnails::load(key.path.clone(), key.size);
        cx.spawn(async move |cx| {
            let image = load.await.and_then(render_image);
            cx.update(|cx| {
                let landed = cx.background_executor().now();
                let image = image.map(|image| Thumb { image, landed });
                let finished =
                    cx.default_global::<Thumbnails>()
                        .cache
                        .finish(key, image, Instant::now());
                for Thumb { image, .. } in finished.evicted {
                    for window in cx.windows() {
                        let image = image.clone();
                        window
                            .update(cx, |_, w, _| {
                                w.drop_image(image).ok();
                            })
                            .ok();
                    }
                }
                for viewer in finished.waiters {
                    cx.notify(viewer);
                }
                pump(cx);
            });
        })
        .detach();
    }
}

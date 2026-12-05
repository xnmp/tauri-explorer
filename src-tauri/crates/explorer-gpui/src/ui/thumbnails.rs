//! The window-wide tile thumbnail cache (`domain::thumbnails`), holding
//! GPU-ready bitmaps. A tile asks for its key while it is drawn; the load
//! runs on the platform runtime (`model::thumbnails`), and when it lands
//! only the views that asked are notified. Evicted bitmaps leave every
//! window's sprite atlas.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::{App, EntityId, Global, RenderImage};

use crate::domain::thumbnails::{ThumbCache, ThumbKey};
use crate::model::thumbnails::Bitmap;

#[derive(Default)]
pub struct Thumbnails {
    cache: ThumbCache<Arc<RenderImage>>,
    waiters: HashMap<ThumbKey, HashSet<EntityId>>,
}

impl Global for Thumbnails {}

/// The bitmap for `key`, or `None` while it loads (or cannot be made), in
/// which case `viewer` is notified when it lands.
pub fn request(key: &ThumbKey, viewer: EntityId, cx: &mut App) -> Option<Arc<RenderImage>> {
    let thumbs = cx.default_global::<Thumbnails>();
    if let Some(image) = thumbs.cache.request(key) {
        return Some(image);
    }
    thumbs
        .waiters
        .entry(key.clone())
        .or_default()
        .insert(viewer);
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
                .map(|(_, image)| image.clone())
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
                let thumbs = cx.default_global::<Thumbnails>();
                let evicted = thumbs.cache.finish(key.clone(), image);
                let waiters = thumbs.waiters.remove(&key).unwrap_or_default();
                for image in evicted {
                    for window in cx.windows() {
                        let image = image.clone();
                        window
                            .update(cx, |_, w, _| {
                                w.drop_image(image).ok();
                            })
                            .ok();
                    }
                }
                for viewer in waiters {
                    cx.notify(viewer);
                }
                pump(cx);
            });
        })
        .detach();
    }
}

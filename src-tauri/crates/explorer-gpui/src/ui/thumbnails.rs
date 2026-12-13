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
    cache: ThumbCache<Landed, EntityId>,
}

/// A bitmap and when it landed, on the executor's clock (the test clock
/// in tests), so a tile can tell a load that just finished from a cache hit.
#[derive(Clone)]
struct Landed(Arc<RenderImage>, Instant);

impl Global for Thumbnails {}

/// The bitmap for `key`, or `None` while it loads (or cannot be made), in
/// which case `viewer` is notified when it lands.
pub fn request(key: &ThumbKey, viewer: EntityId, cx: &mut App) -> Option<Arc<RenderImage>> {
    request_landed(key, viewer, cx).map(|(image, _)| image)
}

/// [`request`], with when the bitmap landed.
pub fn request_landed(
    key: &ThumbKey,
    viewer: EntityId,
    cx: &mut App,
) -> Option<(Arc<RenderImage>, Instant)> {
    let thumbs = cx.default_global::<Thumbnails>();
    if let Some(Landed(image, at)) = thumbs.cache.request(key, viewer, Instant::now()) {
        return Some((image, at));
    }
    pump(cx);
    None
}

/// `key`'s bitmap if it is ready, without asking for it.
pub fn peek(key: &ThumbKey, cx: &App) -> Option<Arc<RenderImage>> {
    match cx.try_global::<Thumbnails>()?.cache.slot(key)? {
        crate::domain::thumbnails::Slot::Ready(Landed(image, _)) => Some(image.clone()),
        _ => None,
    }
}

/// Whether `key`'s load has ended, in a bitmap or a failure.
pub fn settled(key: &ThumbKey, cx: &App) -> bool {
    cx.try_global::<Thumbnails>().is_some_and(|t| {
        matches!(
            t.cache.slot(key),
            Some(
                crate::domain::thumbnails::Slot::Ready(_) | crate::domain::thumbnails::Slot::Failed
            )
        )
    })
}

/// The ready bitmaps of `path`, micro thumbnails aside (tests).
pub fn ready_for_path(path: &str, cx: &App) -> Vec<Arc<RenderImage>> {
    cx.try_global::<Thumbnails>()
        .map(|t| {
            t.cache
                .ready_for_path(path)
                .into_iter()
                .map(|(_, Landed(image, _))| image.clone())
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
        let load = crate::model::thumbnails::load(key.path.clone(), key.size, key.form);
        cx.spawn(async move |cx| {
            let image = load.await.and_then(render_image);
            cx.update(|cx| {
                let at = cx.background_executor().now();
                let finished = cx.default_global::<Thumbnails>().cache.finish(
                    key,
                    image.map(|image| Landed(image, at)),
                    Instant::now(),
                );
                for Landed(image, _) in finished.evicted {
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

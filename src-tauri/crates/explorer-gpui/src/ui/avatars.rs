//! The app-wide author-avatar cache (`domain::git_avatar`), holding
//! GPU-ready images. A commit row asks for its author's key while it is
//! drawn; the lookup runs through `AppState::avatars` and is decoded off
//! the UI thread, and when it lands only the views that asked are
//! notified. Evicted images leave every window's sprite atlas.

use std::sync::Arc;
use std::time::Instant;

use gpui_kit::{App, EntityId, Global, RenderImage};

use crate::domain::git_avatar::{AvatarCache, AvatarKey};
use crate::model::thumbnails::Bitmap;
use crate::ui::app_state::AppState;

#[derive(Default)]
pub struct Avatars {
    cache: AvatarCache<Arc<RenderImage>, EntityId>,
}

impl Global for Avatars {}

/// The image for `key`, or `None` while it loads (or when there is none),
/// in which case `viewer` is notified when it lands.
pub fn request(key: &AvatarKey, viewer: EntityId, cx: &mut App) -> Option<Arc<RenderImage>> {
    let avatars = cx.default_global::<Avatars>();
    if let Some(image) = avatars.cache.request(key, viewer, Instant::now()) {
        return Some(image);
    }
    pump(cx);
    None
}

/// `viewer` starts drawing its rows: requests it makes from now on belong
/// to this draw, and its waiting requests not drawn again within two draws
/// (rows scrolled away) give way before lookups start.
pub fn begin_frame(viewer: EntityId, cx: &mut App) {
    cx.default_global::<Avatars>().cache.begin_frame(&viewer);
}

/// `viewer` stopped drawing avatars, or changed which ones it draws: its
/// waiting lookups that nobody else wants are cancelled.
pub fn forget(viewer: EntityId, cx: &mut App) {
    if let Some(avatars) = cx.try_global::<Avatars>() {
        if avatars.cache.queued() == 0 && avatars.cache.loading() == 0 {
            return;
        }
    } else {
        return;
    }
    cx.global_mut::<Avatars>().cache.forget(&viewer);
}

/// Lookups waiting and running (tests).
pub fn pending(cx: &App) -> (usize, usize) {
    cx.try_global::<Avatars>()
        .map(|a| (a.cache.queued(), a.cache.loading()))
        .unwrap_or_default()
}

fn render_image(bitmap: Bitmap) -> Option<Arc<RenderImage>> {
    let buffer = image::ImageBuffer::from_raw(bitmap.width, bitmap.height, bitmap.bgra)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
}

/// Starts waiting lookups up to the concurrency limit.
fn pump(cx: &mut App) {
    let started = cx.default_global::<Avatars>().cache.start();
    if started.is_empty() {
        return;
    }
    let source = AppState::get(cx).avatars.clone();
    for key in started {
        let lookup = source.lookup(key.email.clone(), key.gravatar);
        // Tracked, so a test settles only after its lookups land.
        let work = crate::ui::mutations::tracked(
            async move {
                match lookup.await {
                    Some(uri) => crate::model::avatars::decode(uri).await,
                    None => None,
                }
            },
            cx,
        );
        cx.spawn(async move |cx| {
            let image = work.await.and_then(render_image);
            cx.update(|cx| {
                let finished =
                    cx.default_global::<Avatars>()
                        .cache
                        .finish(key, image, Instant::now());
                for image in finished.evicted {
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

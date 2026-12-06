//! The window-wide Details Resolution cache (`domain::image_resolution`).
//! A row asks while it is drawn; the header read runs through
//! `explorer_platform::files::image_resolution` on the platform runtime, and
//! when it lands only the views that asked are notified.

use gpui_kit::{App, EntityId, Global};

use crate::domain::image_resolution::{Cache, Key, Lookup};

/// Answers kept: far more than any window shows at once.
const CAPACITY: usize = 4096;

struct Resolutions(Cache<EntityId>);

impl Global for Resolutions {}

/// What `key`'s row shows now; `viewer` is notified when a read lands.
pub fn request(key: &Key, viewer: EntityId, cx: &mut App) -> Lookup {
    if !cx.has_global::<Resolutions>() {
        cx.set_global(Resolutions(Cache::new(CAPACITY)));
    }
    let (lookup, start) = cx.global_mut::<Resolutions>().0.request(key, viewer);
    if start {
        let key = key.clone();
        let read = crate::model::platform::spawn(
            explorer_platform::files::image_resolution::get_image_resolution(key.path.clone()),
        );
        cx.spawn(async move |cx| {
            let value = read.await.map(|r| (r.width, r.height));
            cx.update(|cx| {
                let waiters = cx.global_mut::<Resolutions>().0.finish(key, value);
                for viewer in waiters {
                    cx.notify(viewer);
                }
            });
        })
        .detach();
    }
    lookup
}

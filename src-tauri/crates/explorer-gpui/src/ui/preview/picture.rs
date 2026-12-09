//! The preview's pictures in GPUI's asset cache (#208, scar A:185).
//!
//! GPUI's own image loader decodes whatever a file holds with no bounds:
//! every frame of an animation at full canvas size, an SVG at twice its
//! size, a header's claimed size. The preview draws through this loader
//! instead, which reads the file once and decodes those bytes within the
//! decode budget (`model::picture`). Its cache is keyed by the wire path,
//! like GPUI's, so the pane's eviction of a stale or released picture
//! works the same way.

use std::sync::Arc;

use gpui_kit::{App, Asset, ImageCacheError, ImageSource, RenderImage, Window};

use crate::domain::wire;
use crate::model::picture;

/// The asset loader for the preview's pictures: a wire path to its decoded
/// frames.
pub enum PreviewPicture {}

impl Asset for PreviewPicture {
    type Source = String;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    #[allow(clippy::manual_async_fn)] // the trait's future must be Send
    fn load(
        source: Self::Source,
        _: &mut App,
    ) -> impl std::future::Future<Output = Self::Output> + Send + 'static {
        async move {
            let frames = picture::read(&wire::native(&source))
                .and_then(|bytes| picture::decode(&bytes))
                .map_err(|picture::NoPicture| {
                    ImageCacheError::Asset("Cannot preview image".into())
                })?;
            Ok(Arc::new(RenderImage::new(frames)))
        }
    }
}

/// The image source drawing `path` (wire) through [`PreviewPicture`].
pub fn source(path: &str) -> ImageSource {
    let path = path.to_string();
    ImageSource::Custom(Arc::new(move |window: &mut Window, cx: &mut App| {
        window.use_asset::<PreviewPicture>(&path, cx)
    }))
}

/// Drops `path`'s decoded picture from the asset cache and the GPU atlas.
pub fn evict(path: &str, window: &mut Window, cx: &mut App) {
    let key = path.to_string();
    if let Some(Ok(image)) = window.get_asset::<PreviewPicture>(&key, cx) {
        cx.drop_image(image, Some(window));
    }
    cx.remove_asset::<PreviewPicture>(&key);
}

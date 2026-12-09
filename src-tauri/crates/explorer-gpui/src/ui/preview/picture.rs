//! The preview's pictures in GPUI's asset cache (#208, scar A:185).
//!
//! GPUI's own image loader decodes whatever a file holds with no bounds:
//! every frame of an animation at full canvas size, an SVG at twice its
//! size, a header's claimed size. The preview draws through these loaders
//! instead, which read once and decode within the budget
//! (`model::picture`), with SVGs rasterised on their own worker
//! (`model::svg_worker`).
//!
//! [`PreviewPicture`] draws a file, keyed by its wire path like GPUI's
//! cache, so the pane's eviction of a stale or released picture works the
//! same way. [`DocumentPicture`] draws an HTML preview's images: only
//! `data:` ones, as the WebView's sandbox allows (`img-src data:`), within
//! one budget for the whole document.

use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use gpui_kit::{
    App, Asset, ImageCacheError, ImageSource, RenderImage, SharedString, SharedUri, Window,
};

use crate::domain::image_budget::{DocumentBudget, RGBA};
use crate::domain::preview::{data_url_bytes, is_data_url};
use crate::domain::wire;
use crate::model::picture::{self, Loaded, NoPicture};
use crate::model::svg_worker::SvgWorker;
use crate::ui::app_state::AppState;

type Drawn = Result<Arc<RenderImage>, ImageCacheError>;

fn cannot_preview(_: NoPicture) -> ImageCacheError {
    ImageCacheError::Asset("Cannot preview image".into())
}

/// The frames `loaded` draws: a raster's own, or its SVG rasterised on the
/// worker.
async fn frames(
    loaded: Loaded,
    svg: Arc<SvgWorker>,
    path: Option<String>,
) -> Result<Vec<image::Frame>, NoPicture> {
    match loaded {
        Loaded::Frames(frames) => Ok(frames),
        Loaded::Svg(source) => Ok(vec![svg.render(path, source).await?]),
    }
}

/// The asset loader for the preview's pictures: a wire path to its decoded
/// frames.
pub enum PreviewPicture {}

impl Asset for PreviewPicture {
    type Source = String;
    type Output = Drawn;

    #[allow(clippy::manual_async_fn)] // the trait's future must be Send
    fn load(
        source: Self::Source,
        cx: &mut App,
    ) -> impl std::future::Future<Output = Self::Output> + Send + 'static {
        let svg = AppState::get(cx).svg.clone();
        async move {
            let loaded = picture::load_file(&wire::native(&source)).map_err(cannot_preview)?;
            let frames = frames(loaded, svg, Some(source))
                .await
                .map_err(cannot_preview)?;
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

/// Records that preview `owner` shows picture `path` (or none), so the SVG
/// worker drops jobs for pictures nobody shows any more. A picture whose
/// job was dropped that way is forgotten here, so it is drawn again rather
/// than served as a failure.
pub fn shown(owner: u64, path: Option<&str>, cx: &mut App) {
    let svg = AppState::get(cx).svg.clone();
    if svg.want(owner, path) {
        if let Some(path) = path {
            cx.remove_asset::<PreviewPicture>(&path.to_string());
        }
    }
}

/// A source that draws nothing: an image the preview does not show (the
/// WebView's Markdown never draws `<img>`, and its HTML sandbox only
/// `data:` ones). It never falls back to GPUI's loader.
pub fn refused() -> ImageSource {
    ImageSource::Custom(Arc::new(|_: &mut Window, _: &mut App| {
        Some(Err(ImageCacheError::Asset("Not shown".into())))
    }))
}

// ── HTML documents ────────────────────────────────────────────────────────

/// One HTML preview's pictures: the budget they share and those decoded,
/// to evict when the document goes.
pub struct Document {
    id: u64,
    budget: Mutex<DocumentBudget>,
    decoded: Mutex<Vec<SharedUri>>,
}

impl Document {
    pub fn new() -> Arc<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Arc::new(Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            budget: Mutex::default(),
            decoded: Mutex::default(),
        })
    }

    /// The keys of the pictures it has decoded (or tried to).
    pub fn pictures(self: &Arc<Self>) -> Vec<DocumentImage> {
        self.decoded
            .lock()
            .unwrap()
            .iter()
            .map(|uri| DocumentImage {
                doc: self.clone(),
                uri: uri.clone(),
            })
            .collect()
    }
}

/// A document's image: its `data:` URL in that document.
#[derive(Clone)]
pub struct DocumentImage {
    doc: Arc<Document>,
    uri: SharedUri,
}

impl PartialEq for DocumentImage {
    fn eq(&self, other: &Self) -> bool {
        self.doc.id == other.doc.id && self.uri == other.uri
    }
}

impl Eq for DocumentImage {}

impl Hash for DocumentImage {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.doc.id.hash(state);
        self.uri.hash(state);
    }
}

/// The asset loader for an HTML document's `data:` images: each decode
/// reserves its estimate from the document's budget first.
pub enum DocumentPicture {}

impl Asset for DocumentPicture {
    type Source = DocumentImage;
    type Output = Drawn;

    #[allow(clippy::manual_async_fn)] // the trait's future must be Send
    fn load(
        image: Self::Source,
        cx: &mut App,
    ) -> impl std::future::Future<Output = Self::Output> + Send + 'static {
        let svg = AppState::get(cx).svg.clone();
        async move {
            image.doc.decoded.lock().unwrap().push(image.uri.clone());
            let bytes = data_url_bytes(&image.uri).ok_or(NoPicture);
            let bytes = bytes.map_err(cannot_preview)?;
            let estimate = picture::probe(&bytes).map_err(cannot_preview)?;
            if !image
                .doc
                .budget
                .lock()
                .unwrap()
                .reserve(estimate.decoded_pixels() * RGBA)
            {
                return Err(ImageCacheError::Asset(SharedString::from(
                    "Past the document's picture budget",
                )));
            }
            let loaded = picture::load_bytes(bytes).map_err(cannot_preview)?;
            let frames = frames(loaded, svg, None).await.map_err(cannot_preview)?;
            Ok(Arc::new(RenderImage::new(frames)))
        }
    }
}

/// The source of image `uri` in HTML document `doc`: a `data:` image
/// through [`DocumentPicture`], anything else [`refused`].
pub fn document_source(doc: &Arc<Document>, uri: &SharedUri) -> ImageSource {
    if !is_data_url(uri) {
        return refused();
    }
    let key = DocumentImage {
        doc: doc.clone(),
        uri: uri.clone(),
    };
    ImageSource::Custom(Arc::new(move |window: &mut Window, cx: &mut App| {
        window.use_asset::<DocumentPicture>(&key, cx)
    }))
}

/// Drops every picture `doc` decoded from the asset cache and the atlas.
pub fn evict_document(doc: &Arc<Document>, window: &mut Window, cx: &mut App) {
    for key in doc.pictures() {
        if let Some(Ok(image)) = window.get_asset::<DocumentPicture>(&key, cx) {
            cx.drop_image(image, Some(window));
        }
        cx.remove_asset::<DocumentPicture>(&key);
    }
    doc.decoded.lock().unwrap().clear();
}

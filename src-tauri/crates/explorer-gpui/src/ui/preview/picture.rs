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
//! same way; it records what each decode produced (`AppState::decoded`),
//! which the revisit cache counts. [`DocumentPicture`] draws an HTML
//! preview's images: only `data:` ones, as the WebView's sandbox allows
//! (`img-src data:`), within one budget for the whole document, reserved
//! from what each decode produced.

use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
        let state = AppState::get(cx);
        let (svg, sizes) = (state.svg.clone(), state.decoded.clone());
        let decode = sizes.lock().unwrap().start(&source);
        async move {
            let path = wire::native(&source);
            let drawn = match picture::load_file(&path) {
                Ok(loaded) => frames(loaded, svg, Some(source.clone())).await,
                Err(e) => Err(e),
            };
            let pixels = drawn.as_deref().map_or(0, picture::decoded_pixels);
            sizes.lock().unwrap().finish(&source, decode, pixels);
            Ok(Arc::new(RenderImage::new(drawn.map_err(cannot_preview)?)))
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
    forget(path, cx);
}

/// Drops `path`'s picture from the asset cache: its size and whether its
/// SVG job was dropped go with it.
fn forget(path: &str, cx: &mut App) {
    cx.remove_asset::<PreviewPicture>(&path.to_string());
    let state = AppState::get(cx);
    state.decoded.lock().unwrap().forget(path);
    state.svg.forget(path);
}

/// Records that preview `owner` shows picture `path` (or none), so the SVG
/// worker drops jobs for pictures nobody shows any more. A picture whose
/// job was dropped that way is forgotten here, so it is drawn again rather
/// than served as a failure.
pub fn shown(owner: u64, path: Option<&str>, cx: &mut App) {
    let svg = AppState::get(cx).svg.clone();
    if svg.want(owner, path) {
        if let Some(path) = path {
            forget(path, cx);
        }
    }
}

/// Preview `owner` is gone (its window closed): it shows nothing, and the
/// worker forgets it.
pub fn released(owner: u64, cx: &mut App) {
    AppState::get(cx).svg.release(owner);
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
    /// One decode at a time: a decode holds up to the budget before it is
    /// counted, so the page's pictures never decode side by side.
    turn: futures::lock::Mutex<()>,
    decoded: Mutex<Vec<SharedUri>>,
    /// Evicted: it draws nothing more, so nothing is cached under it
    /// after its eviction.
    retired: AtomicBool,
}

impl Document {
    pub fn new() -> Arc<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Arc::new(Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            budget: Mutex::default(),
            turn: futures::lock::Mutex::new(()),
            decoded: Mutex::default(),
            retired: AtomicBool::new(false),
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

/// The asset loader for an HTML document's `data:` images: each decode,
/// once done, reserves what it produced from the document's budget, and
/// one past it is dropped (the earlier ones stay).
pub enum DocumentPicture {}

impl Asset for DocumentPicture {
    type Source = DocumentImage;
    type Output = Drawn;

    #[allow(clippy::manual_async_fn)] // the trait's future must be Send
    fn load(
        image: Self::Source,
        cx: &mut App,
    ) -> impl std::future::Future<Output = Self::Output> + Send + 'static {
        // Recorded now, so an eviction of the document before this runs
        // still finds the key.
        image.doc.decoded.lock().unwrap().push(image.uri.clone());
        let svg = AppState::get(cx).svg.clone();
        async move {
            let _turn = image.doc.turn.lock().await;
            let bytes = data_url_bytes(&image.uri).ok_or(NoPicture);
            let loaded = picture::load_bytes(bytes.map_err(cannot_preview)?);
            let frames = frames(loaded.map_err(cannot_preview)?, svg, None)
                .await
                .map_err(cannot_preview)?;
            let produced = picture::decoded_pixels(&frames) * RGBA;
            if !image.doc.budget.lock().unwrap().reserve(produced) {
                return Err(ImageCacheError::Asset(SharedString::from(
                    "Past the document's picture budget",
                )));
            }
            Ok(Arc::new(RenderImage::new(frames)))
        }
    }
}

/// Image `uri` of HTML document `doc`, when the document draws it: a
/// `data:` image of a document not yet evicted.
pub fn document_image(doc: &Arc<Document>, uri: &SharedUri) -> Option<DocumentImage> {
    (is_data_url(uri) && !doc.retired.load(Ordering::Relaxed)).then(|| DocumentImage {
        doc: doc.clone(),
        uri: uri.clone(),
    })
}

/// The source of image `uri` in HTML document `doc`: a drawn image through
/// [`DocumentPicture`], anything else [`refused`].
pub fn document_source(doc: &Arc<Document>, uri: &SharedUri) -> ImageSource {
    let Some(key) = document_image(doc, uri) else {
        return refused();
    };
    ImageSource::Custom(Arc::new(move |window: &mut Window, cx: &mut App| {
        window.use_asset::<DocumentPicture>(&key, cx)
    }))
}

/// Drops every picture `doc` decoded from the asset cache and the atlas;
/// it draws none after.
pub fn evict_document(doc: &Arc<Document>, window: &mut Window, cx: &mut App) {
    doc.retired.store(true, Ordering::Relaxed);
    for key in doc.pictures() {
        if let Some(Ok(image)) = window.get_asset::<DocumentPicture>(&key, cx) {
            cx.drop_image(image, Some(window));
        }
        cx.remove_asset::<DocumentPicture>(&key);
    }
    doc.decoded.lock().unwrap().clear();
}

//! The preview's pictures in GPUI's asset cache (#208, scar A:185).
//!
//! GPUI's own image loader decodes whatever a file holds with no bounds:
//! every frame of an animation at full canvas size, an SVG at twice its
//! size, a header's claimed size. The preview draws through these loaders
//! instead, which read once and decode within the budget
//! (`model::picture`), with SVGs rasterised in a child process
//! (`model::svg_worker`, `model::svg_raster`).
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
use std::sync::{Arc, Mutex, Weak};

use gpui_kit::{
    App, Asset, ImageCacheError, ImageSource, RenderImage, SharedString, SharedUri, Window,
};

use crate::domain::image_budget::{DocumentBudget, RGBA};
use crate::domain::preview::{classify, data_url_bytes, is_data_url, PreviewKind};
use crate::domain::wire;
use crate::model::picture::{self, contained, Loaded, NoPicture};
use crate::model::svg_worker::SvgWorker;
use crate::model::LockExt;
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
        let decode = sizes.lock_or_recover().start(&source);
        async move {
            let path = wire::native(&source);
            // An audio file's picture is its cover art (`audio-cover`).
            let audio = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| classify(n, false) == PreviewKind::AudioCover);
            let loaded = if audio {
                match crate::model::preview::audio_cover(source.clone()).await {
                    Some(bytes) => contained(|| picture::load_bytes(bytes)),
                    None => Err(NoPicture),
                }
            } else {
                picture::load_file_or_rendition(source.clone()).await
            };
            let drawn = match loaded {
                Ok(loaded) => frames(loaded, svg, Some(source.clone())).await,
                Err(e) => Err(e),
            };
            let pixels = drawn.as_deref().map_or(0, picture::decoded_pixels);
            let image = drawn.map(|frames| Arc::new(RenderImage::new(frames)));
            let handle = image.as_ref().ok().map(Arc::downgrade);
            sizes
                .lock_or_recover()
                .finish(&source, decode, pixels, handle);
            image.map_err(cannot_preview)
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

/// Pictures no longer shown, to leave GPUI's atlas at their owner's next
/// draw: until then the last frame still shows them.
#[derive(Default)]
pub struct Retired(Vec<Arc<RenderImage>>);

impl Extend<Arc<RenderImage>> for Retired {
    fn extend<I: IntoIterator<Item = Arc<RenderImage>>>(&mut self, images: I) {
        self.0.extend(images);
    }
}

impl Retired {
    /// The owner is drawing in `window`: they leave every window's atlas.
    pub fn drop_now(&mut self, window: &mut Window, cx: &mut App) {
        for image in self.0.drain(..) {
            cx.drop_image(image, Some(window));
        }
    }

    /// The owner is not drawn again: they leave after this update, as a
    /// window being updated is not in the window list.
    pub fn drop_later(self, cx: &mut App) {
        if self.0.is_empty() {
            return;
        }
        cx.defer(move |cx| {
            for image in self.0 {
                cx.drop_image(image, None);
            }
        });
    }
}

/// Drops `path`'s decoded picture from the asset cache and the GPU atlas.
/// It looks the picture up in what the shell recorded, never in GPUI's
/// cache, whose lookup starts a load of a picture it does not hold.
pub fn evict(path: &str, window: &mut Window, cx: &mut App) {
    if let Some(image) = forget(path, cx) {
        cx.drop_image(image, Some(window));
    }
}

/// Drops `path`'s picture from the asset cache: its size and whether its
/// SVG should be drawn again go with it. Returns what it drew, while
/// anything still holds it (taken before the cache lets go of it).
pub(super) fn forget(path: &str, cx: &mut App) -> Option<Arc<RenderImage>> {
    let state = AppState::get(cx);
    let drawn = state.decoded.lock_or_recover().forget(path);
    state.svg.forget(path);
    let image = drawn.and_then(|weak| weak.upgrade());
    cx.remove_asset::<PreviewPicture>(&path.to_string());
    image
}

/// Records that preview `owner` shows picture `path` (or none), so the SVG
/// worker drops jobs for pictures nobody shows any more. A picture whose
/// job was dropped that way is forgotten here, so it is drawn again rather
/// than served as a failure.
pub fn shown(owner: u64, path: Option<&str>, cx: &mut App) {
    let svg = AppState::get(cx).svg.clone();
    if svg.want(owner, path) {
        if let Some(path) = path {
            // A failure: nothing drawn to drop from the atlas.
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
    /// What its loads drew, to drop from the atlas when it goes.
    drawn: Mutex<Vec<Weak<RenderImage>>>,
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
            drawn: Mutex::default(),
            retired: AtomicBool::new(false),
        })
    }

    /// The keys of the pictures it has decoded (or tried to).
    pub fn pictures(self: &Arc<Self>) -> Vec<DocumentImage> {
        self.decoded
            .lock_or_recover()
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
        // still finds the key; a retired document starts nothing.
        let doc = image.doc.clone();
        let live = !doc.retired.load(Ordering::SeqCst);
        if live {
            doc.decoded.lock_or_recover().push(image.uri.clone());
        }
        let svg = AppState::get(cx).svg.clone();
        async move {
            let retired = || ImageCacheError::Asset(SharedString::from("Not shown"));
            if !live {
                return Err(retired());
            }
            let _turn = doc.turn.lock().await;
            if doc.retired.load(Ordering::SeqCst) {
                return Err(retired());
            }
            let bytes = data_url_bytes(&image.uri).ok_or(NoPicture);
            let bytes = bytes.map_err(cannot_preview)?;
            let loaded = contained(|| picture::load_bytes(bytes));
            let frames = frames(loaded.map_err(cannot_preview)?, svg, None)
                .await
                .map_err(cannot_preview)?;
            let produced = picture::decoded_pixels(&frames) * RGBA;
            if !doc.budget.lock_or_recover().reserve(produced) {
                return Err(ImageCacheError::Asset(SharedString::from(
                    "Past the document's picture budget",
                )));
            }
            let drawn = Arc::new(RenderImage::new(frames));
            // Under the lock its eviction takes after retiring it: either
            // the eviction sees this picture, or this sees the retirement.
            let mut held = doc.drawn.lock_or_recover();
            if doc.retired.load(Ordering::SeqCst) {
                return Err(retired());
            }
            held.push(Arc::downgrade(&drawn));
            Ok(drawn)
        }
    }
}

/// Image `uri` of HTML document `doc`, when the document draws it: a
/// `data:` image of a document not yet evicted.
pub fn document_image(doc: &Arc<Document>, uri: &SharedUri) -> Option<DocumentImage> {
    (is_data_url(uri) && !doc.retired.load(Ordering::SeqCst)).then(|| DocumentImage {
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
/// it draws none after. It never fetches a picture, which would start a
/// load of one not yet cached.
pub fn evict_document(doc: &Arc<Document>, window: &mut Window, cx: &mut App) {
    doc.retired.store(true, Ordering::SeqCst);
    // Taken before the cache lets go of them.
    let drawn: Vec<_> = std::mem::take(&mut *doc.drawn.lock_or_recover())
        .into_iter()
        .filter_map(|weak| weak.upgrade())
        .collect();
    let uris: std::collections::HashSet<SharedUri> =
        std::mem::take(&mut *doc.decoded.lock_or_recover())
            .into_iter()
            .collect();
    for uri in uris {
        cx.remove_asset::<DocumentPicture>(&DocumentImage {
            doc: doc.clone(),
            uri,
        });
    }
    for image in drawn {
        cx.drop_image(image, Some(window));
    }
}

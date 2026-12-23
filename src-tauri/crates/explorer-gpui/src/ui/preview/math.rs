//! Math in the Markdown preview (#1393, `domain/markdown-math.ts`).
//!
//! `domain::markdown_math` leaves the `TextView` a placeholder for every
//! formula the WebView typesets; the two plugins here draw them, inline
//! (`.katex`) and as a display block (`.md-math-block`). The TeX is laid
//! out and drawn by the out-of-process helper (`model::math_raster`), never
//! in the shell.
//!
//! #1418: math must not lag arrow navigation. Nothing is typeset on the UI
//! thread: a formula without a picture shows its source, asks for one, and
//! the preview sends what is asked in one job to the helper. Leaving the
//! file drops the job (killing its child), so a file the selection passes
//! over is never typeset. Pictures are cached per expression (its TeX, style,
//! size, colour and scale) across files, so going back typesets nothing.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::text::{
    markdown_ast as mdast, InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext,
    MarkdownPlugin,
};
use gpui_kit::*;

use crate::domain::markdown_math::{placeholder, Found, Prepared};
use crate::domain::weighted_lru::WeightedLru;
use crate::model::math_raster::{self, Formula, MathJob, Request, MAX_FORMULAS};
use crate::model::LockExt;
use crate::ui::app_state::AppState;
use crate::ui::preview::{PreviewContent, PreviewView};

/// `.katex { font-size: 1.21em }` (KaTeX's stylesheet).
const KATEX_EM: f32 = 1.21;
/// `throwOnError: false` shows the source in this colour.
const ERROR: u32 = 0xcc0000;
/// The most typeset formulas kept, and their pixels' bytes.
const MAX_ENTRIES: usize = 4096;
const MAX_BYTES: u64 = 128 << 20;
/// The most bytes of pictures one document holds (its working set).
const MAX_DOCUMENT_BYTES: u64 = 256 << 20;
/// The note a formula past its document's working set shows.
const TOO_LARGE: &str = " (too large to display)";

/// What a formula is drawn at: the surrounding text's size (logical
/// pixels), the window's scale and the text colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    pub font: f32,
    pub scale: f32,
    pub color: [u8; 4],
}

impl Params {
    pub fn new(font: Pixels, scale: f32, color: Hsla) -> Self {
        let c = Rgba::from(color);
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Self {
            font: f32::from(font),
            scale,
            color: [byte(c.r), byte(c.g), byte(c.b), byte(c.a)],
        }
    }
}

/// One formula at one size, scale and colour.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MathKey {
    tex: Arc<str>,
    display: bool,
    /// Font and scale in 1/64ths.
    font: u32,
    scale: u32,
    color: [u8; 4],
}

impl MathKey {
    pub fn new(found: &Found, params: Params) -> Self {
        let q = |v: f32| (v.max(0.0) * 64.0).round() as u32;
        Self {
            tex: found.tex.clone(),
            display: found.display,
            font: q(params.font),
            scale: q(params.scale),
            color: params.color,
        }
    }

    /// The group a request draws together: one size, scale and colour.
    fn group(&self) -> (u32, u32, [u8; 4]) {
        (self.font, self.scale, self.color)
    }

    fn px_per_em(&self) -> f32 {
        self.font as f32 / 64.0 * KATEX_EM * self.scale as f32 / 64.0
    }

    fn scale(&self) -> f32 {
        (self.scale as f32 / 64.0).max(1.0 / 64.0)
    }
}

/// Pictures nothing holds any more, for a preview to drop from GPUI's atlas.
type Retired = Arc<Mutex<Vec<Arc<RenderImage>>>>;

/// A formula's pixels. The cache and every preview showing it share it; the
/// last to let go retires it.
pub struct Picture {
    image: Arc<RenderImage>,
    retired: Retired,
}

impl Drop for Picture {
    fn drop(&mut self) {
        self.retired.lock_or_recover().push(self.image.clone());
    }
}

/// A typeset formula, in logical pixels.
pub enum Typeset {
    Drawn {
        picture: Picture,
        width: f32,
        height: f32,
        /// From the top.
        baseline: f32,
    },
    /// KaTeX's error, or the helper's failure: the source shows in red.
    Failed(SharedString),
    /// Past the document's working set: the source shows, with a note.
    TooLarge,
}

impl Typeset {
    /// The helper's answer for `key`; its picture goes to `retired` in the end.
    fn from_answer(key: &MathKey, answer: math_raster::Typeset, retired: &Retired) -> Self {
        let scale = key.scale();
        match answer {
            Ok(drawn) => {
                let (w, h) = drawn.frame.buffer().dimensions();
                let height = h as f32 / scale;
                Typeset::Drawn {
                    picture: Picture {
                        image: Arc::new(RenderImage::new(vec![drawn.frame])),
                        retired: retired.clone(),
                    },
                    width: w as f32 / scale,
                    height,
                    // Within the picture, whose size is rounded: a baseline
                    // below it would make the text flow drop the picture.
                    baseline: (drawn.baseline / scale).clamp(0.0, height),
                }
            }
            // The helper ran out of the request's budget before this
            // formula: not KaTeX's error (PV-a-R1).
            Err(message) if message == math_raster::PAST_BUDGET => Typeset::TooLarge,
            Err(message) => Typeset::Failed(message.into()),
        }
    }

    /// Whether the shared cache may keep it: past a budget says nothing
    /// about the formula, which fits in another document.
    fn cacheable(&self) -> bool {
        !matches!(self, Typeset::TooLarge)
    }

    /// Its pixels' bytes (a little for an error).
    fn weight(&self) -> u64 {
        match self {
            Typeset::Drawn { picture, .. } => {
                let size = picture.image.size(0);
                u64::from(size.width.0.max(0) as u32) * u64::from(size.height.0.max(0) as u32) * 4
            }
            Typeset::Failed(_) | Typeset::TooLarge => 64,
        }
    }
}

/// The typeset formulas every preview shares (`AppState::math`). Its
/// eviction only drops its own reference: a preview holds what it shows
/// ([`Typesetter`]), so nothing on screen is ever typeset again because the
/// cache let it go.
pub struct MathCache {
    formulas: Mutex<WeightedLru<MathKey, Arc<Typeset>>>,
    retired: Retired,
    /// The most bytes one document's working set holds.
    document_budget: u64,
    /// How many pictures have been sent out of GPUI's atlas.
    #[cfg(any(test, feature = "test-support"))]
    dropped: std::sync::atomic::AtomicUsize,
}

impl Default for MathCache {
    fn default() -> Self {
        Self::new(MAX_ENTRIES, MAX_BYTES)
    }
}

impl MathCache {
    pub fn new(max_entries: usize, max_bytes: u64) -> Self {
        Self {
            formulas: Mutex::new(WeightedLru::new(max_entries, max_bytes)),
            retired: Retired::default(),
            document_budget: MAX_DOCUMENT_BYTES,
            #[cfg(any(test, feature = "test-support"))]
            dropped: Default::default(),
        }
    }

    /// The same, with each document's working set at most `bytes`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_document_budget(self, bytes: u64) -> Self {
        Self {
            document_budget: bytes,
            ..self
        }
    }

    pub fn get(&self, key: &MathKey) -> Option<Arc<Typeset>> {
        self.formulas.lock_or_recover().get(key).cloned()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn contains(&self, key: &MathKey) -> bool {
        self.formulas.lock_or_recover().contains(key)
    }

    /// Whether it holds `tex` typeset at any size.
    #[cfg(any(test, feature = "test-support"))]
    pub fn holds(&self, tex: &str) -> bool {
        let formulas = self.formulas.lock_or_recover();
        let held = formulas.iter().any(|(k, _)| &*k.tex == tex);
        held
    }

    /// How many formulas it holds.
    #[cfg(any(test, feature = "test-support"))]
    pub fn len(&self) -> usize {
        self.formulas.lock_or_recover().len()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn store(&self, key: MathKey, typeset: Arc<Typeset>) {
        let weight = typeset.weight();
        self.formulas.lock_or_recover().insert(key, typeset, weight);
    }

    /// The pictures to drop from GPUI's atlas, counted as dropped: every
    /// caller drops them.
    fn take_retired(&self) -> Vec<Arc<RenderImage>> {
        let images = std::mem::take(&mut *self.retired.lock_or_recover());
        #[cfg(any(test, feature = "test-support"))]
        self.dropped
            .fetch_add(images.len(), std::sync::atomic::Ordering::Relaxed);
        images
    }

    /// How many pictures previews have dropped from GPUI's atlas.
    #[cfg(any(test, feature = "test-support"))]
    pub fn dropped_count(&self) -> usize {
        self.dropped.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// How many pictures wait to leave GPUI's atlas (PV-a-R2: none once a
    /// preview has drawn, or been released, after letting them go).
    #[cfg(any(test, feature = "test-support"))]
    pub fn retired_count(&self) -> usize {
        self.retired.lock_or_recover().len()
    }

    /// Drops the pictures no longer held from every window's atlas.
    pub fn drop_retired(&self, window: &mut Window, cx: &mut App) {
        for image in self.take_retired() {
            cx.drop_image(image, Some(window));
        }
    }
}

/// A preview's math: the document it shows, what that was given and asks
/// for, and the job typesetting it. Another document, size, scale or colour
/// starts a new one, which drops the job (killing its child) and lets go of
/// the pictures.
#[derive(Default)]
pub struct Typesetter {
    /// The document shown and its body text's parameters.
    shown: Option<(Arc<Prepared>, Params)>,
    /// Every formula asked for, once: `None` until it is answered, then
    /// drawn, failed (its source shows; the next file retries it) or past
    /// the working set. Held whatever the shared cache evicts.
    formulas: HashMap<MathKey, Option<Arc<Typeset>>>,
    /// The bytes of the pictures it was given.
    bytes: u64,
    /// Asked for, and not sent to the helper yet.
    queue: Vec<MathKey>,
    task: Option<Task<()>>,
}

impl Typesetter {
    /// Asks for `key`; whether a job must be scheduled for it.
    fn want(&mut self, key: &MathKey) -> bool {
        if self.formulas.contains_key(key) {
            return false;
        }
        self.formulas.insert(key.clone(), None);
        self.queue.push(key.clone());
        self.queue.len() == 1
    }

    /// What this document was given for `key`.
    fn held(&self, key: &MathKey) -> Option<Arc<Typeset>> {
        self.formulas.get(key).cloned().flatten()
    }

    /// Keeps `typeset` for `key` within `budget` bytes in all, or
    /// [`Typeset::TooLarge`] past it; what is kept. A key already held
    /// keeps what it has.
    fn adopt(&mut self, key: &MathKey, typeset: Arc<Typeset>, budget: u64) -> Arc<Typeset> {
        if let Some(held) = self.held(key) {
            return held;
        }
        let weight = typeset.weight();
        let kept = if self.bytes.saturating_add(weight) > budget {
            Arc::new(Typeset::TooLarge)
        } else {
            self.bytes += weight;
            typeset
        };
        self.formulas.insert(key.clone(), Some(kept.clone()));
        kept
    }

    /// The next request: queued formulas of one group, up to [`MAX_FORMULAS`];
    /// those the cache holds are taken from it.
    fn take_batch(&mut self, cache: &MathCache) -> Vec<MathKey> {
        let mut batch: Vec<MathKey> = Vec::new();
        for key in std::mem::take(&mut self.queue) {
            if let Some(typeset) = cache.get(&key) {
                self.adopt(&key, typeset, cache.document_budget);
            } else if batch
                .first()
                .is_none_or(|first| first.group() == key.group() && batch.len() < MAX_FORMULAS)
            {
                batch.push(key);
            } else {
                self.queue.push(key);
            }
        }
        batch
    }

    /// A helper child ended without an answer (crash or deadline): fail the
    /// batch's formulas so they show their source (per-formula KaTeX errors
    /// already come back individually from the child, SUB-5).
    fn fail(&mut self, keys: &[MathKey], budget: u64) {
        for key in keys {
            let typeset = Typeset::Failed("The formula could not be typeset.".into());
            self.adopt(key, Arc::new(typeset), budget);
        }
    }

    /// Whether no job runs or waits.
    #[cfg(any(test, feature = "test-support"))]
    pub fn is_idle(&self) -> bool {
        self.task.is_none() && self.queue.is_empty()
    }

    /// The preview is gone: what it held leaves the atlas, after the
    /// update that released it (a window drawing then is not in the
    /// window list), as the video player's frames do (PV-a-R2).
    pub fn release(&mut self, cache: &MathCache, cx: &mut App) {
        *self = Self::default();
        let images = cache.take_retired();
        if images.is_empty() {
            return;
        }
        cx.defer(move |cx| {
            for image in images {
                cx.drop_image(image, None);
            }
        });
    }
}

/// One formula of the shown document, as tests see it.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub tex: String,
    pub display: bool,
    pub block: bool,
    pub state: State,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// Shown as its source until the helper answers.
    Pending,
    /// Drawn, `width` by `height` logical pixels; `ink` whether any pixel
    /// is opaque (KaTeX's fonts drew it).
    Drawn {
        width: f32,
        height: f32,
        ink: bool,
    },
    Failed(String),
    /// Past the document's working set: its source shows, with a note.
    TooLarge,
}

impl PreviewView {
    /// Shows `document`'s math (`None`: none) at its body text's size and
    /// colour: a new one asks for all its formulas. What the last one let go
    /// of leaves the atlas now, whatever is shown next (PV-a-R2).
    pub(super) fn show_math(
        &mut self,
        document: Option<(&Arc<Prepared>, Params)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let same = match (&self.math.shown, document) {
            (Some((shown, at)), Some((new, body))) => Arc::ptr_eq(shown, new) && *at == body,
            (shown, new) => shown.is_none() && new.is_none(),
        };
        if !same {
            self.math = Typesetter {
                shown: document.map(|(document, body)| (document.clone(), body)),
                ..Default::default()
            };
            if let Some((document, body)) = document {
                for found in &document.formulas {
                    self.formula(&MathKey::new(found, body), cx);
                }
            }
        }
        let cache = AppState::get(cx).math.clone();
        cache.drop_retired(window, cx);
    }

    /// Adds the plugins drawing `document`'s math to its `view`.
    pub(super) fn with_math(
        view: gpui_kit::component::text::TextView,
        document: &Arc<Prepared>,
        body: Params,
        cx: &mut Context<Self>,
    ) -> gpui_kit::component::text::TextView {
        let plugin = |block| MathPlugin {
            block,
            document: document.clone(),
            owner: cx.weak_entity(),
            body,
        };
        view.plugin(plugin(false)).plugin(plugin(true))
    }

    /// `key`'s picture or error, or `None` while it is asked for. What the
    /// document was given, else the cache's (kept in the document's working
    /// set from now on), else asked for once.
    fn formula(&mut self, key: &MathKey, cx: &mut Context<Self>) -> Option<Arc<Typeset>> {
        if let Some(asked) = self.math.formulas.get(key) {
            return asked.clone();
        }
        let cache = &AppState::get(cx).math;
        if let Some(typeset) = cache.get(key) {
            return Some(self.math.adopt(key, typeset, cache.document_budget));
        }
        if self.math.want(key) {
            let owner = cx.weak_entity();
            cx.defer(move |cx| {
                owner.update(cx, |view, cx| view.typeset_math(cx)).ok();
            });
        }
        None
    }

    /// Sends what was asked for to the helper, one job at a time.
    fn typeset_math(&mut self, cx: &mut Context<Self>) {
        if self.math.task.is_some() {
            return;
        }
        let Some(document) = self.math.shown.as_ref().map(|(d, _)| d.clone()) else {
            return;
        };
        let state = AppState::get(cx);
        let cache = state.math.clone();
        let keys = self.math.take_batch(&cache);
        let Some(first) = keys.first() else {
            // Formulas taken from the cache show at the next frame.
            cx.notify();
            return;
        };
        let request = Request {
            px_per_em: first.px_per_em(),
            color: first.color,
            formulas: keys
                .iter()
                .map(|k| Formula {
                    tex: k.tex.to_string(),
                    display: k.display,
                })
                .collect(),
        };
        let path = self.subject().map(|s| s.path.clone());
        let job = state.svg.run_reporting(path, MathJob(Arc::new(request)));
        self.math.task = Some(cx.spawn(async move |this, cx| {
            let answer = job.await;
            this.update(cx, |this, cx| {
                this.math.task = None;
                // The selection left the file: what it typeset is dropped,
                // so a file passed over is never typeset (#1418).
                let left = match this.content() {
                    PreviewContent::Markdown { math: Some(m), .. } => !Arc::ptr_eq(m, &document),
                    _ => true,
                };
                if left {
                    return;
                }
                match answer {
                    Ok(answers) => {
                        for (key, answer) in keys.iter().zip(answers) {
                            let typeset =
                                Arc::new(Typeset::from_answer(key, answer, &cache.retired));
                            if typeset.cacheable() {
                                cache.store(key.clone(), typeset.clone());
                            }
                            this.math.adopt(key, typeset, cache.document_budget);
                        }
                    }
                    Err(_) => this.math.fail(&keys, cache.document_budget),
                }
                this.typeset_math(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    /// Whether no math job runs or waits.
    #[cfg(any(test, feature = "test-support"))]
    pub fn math_idle(&self) -> bool {
        self.math.is_idle()
    }

    /// The shown document's formulas at its body text's size and colour.
    #[cfg(any(test, feature = "test-support"))]
    pub fn math(&self, _: &App) -> Vec<Shown> {
        let Some((document, body)) = self.math.shown.as_ref() else {
            return Vec::new();
        };
        document
            .formulas
            .iter()
            .map(|found| {
                let key = MathKey::new(found, *body);
                let state = match self.math.held(&key).as_deref() {
                    Some(Typeset::Drawn {
                        picture,
                        width,
                        height,
                        ..
                    }) => State::Drawn {
                        width: *width,
                        height: *height,
                        ink: picture
                            .image
                            .as_bytes(0)
                            .is_some_and(|b| b.as_chunks::<4>().0.iter().any(|p| p[3] > 0)),
                    },
                    Some(Typeset::Failed(message)) => State::Failed(message.to_string()),
                    Some(Typeset::TooLarge) => State::TooLarge,
                    None => State::Pending,
                };
                Shown {
                    tex: found.tex.to_string(),
                    display: found.display,
                    block: found.block,
                    state,
                }
            })
            .collect()
    }
}

/// Draws the placeholders: inline (`md-math`) or display blocks
/// (`md-math-block`).
struct MathPlugin {
    block: bool,
    document: Arc<Prepared>,
    owner: WeakEntity<PreviewView>,
    /// The body text's size and colour, for blocks.
    body: Params,
}

impl MathPlugin {
    /// [`PreviewView::formula`].
    fn lookup(&self, key: &MathKey, cx: &mut App) -> Option<Arc<Typeset>> {
        self.owner
            .update(cx, |view, cx| view.formula(key, cx))
            .ok()
            .flatten()
    }

    fn found(&self, node: &MarkdownNode) -> Option<(usize, &Found)> {
        let index = *node.data::<usize>()?;
        Some((index, self.document.formulas.get(index)?))
    }
}

fn draw(picture: &Picture, width: f32, height: f32) -> Img {
    img(ImageSource::Render(picture.image.clone()))
        .flex_none()
        .w(px(width))
        .h(px(height))
}

/// KaTeX's `throwOnError: false` rendering: the source, in red.
fn source_in_red(tex: &str) -> Div {
    let tex = SharedString::from(tex.to_string());
    div()
        .text_color(rgb(ERROR))
        .child(tex.clone().test_text(tex))
}

/// A formula past its document's working set: its source and a note.
fn too_large(tex: &str) -> Div {
    let text = SharedString::from(format!("{tex}{TOO_LARGE}"));
    div().child(text.clone().test_text(text))
}

impl MarkdownPlugin for MathPlugin {
    fn is_block(&self) -> bool {
        self.block
    }

    fn name(&self) -> &str {
        if self.block {
            "md-math-block"
        } else {
            "md-math"
        }
    }

    fn parse(&self, node: &mdast::Node, _: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let index = match (node, self.block) {
            (mdast::Node::InlineMath(math), false) => placeholder(&math.value)?,
            (mdast::Node::Math(math), true) => placeholder(&math.value)?,
            _ => return None,
        };
        let found = self.document.formulas.get(index)?;
        Some(
            MarkdownNode::new(self.name().to_string(), index)
                .text(found.tex.to_string())
                .markdown(found.raw.clone())
                .accessibility_label(found.tex.to_string()),
        )
    }

    /// A display block: centred, scrolling sideways when wider than the
    /// pane (`.md-math-block { margin: .8em 0; max-width: 100%;
    /// overflow-x: auto }`).
    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some((index, found)) = self.found(node) else {
            return div().into_any_element();
        };
        let params = Params {
            scale: window.scale_factor(),
            ..self.body
        };
        let key = MathKey::new(found, params);
        let content = match self.lookup(&key, cx).as_deref() {
            Some(Typeset::Drawn {
                picture,
                width,
                height,
                ..
            }) => div()
                .id(("md-math-picture", index))
                .test_support()
                .flex_none()
                // Centred while it fits; wider, it starts at the left edge
                // and scrolls (auto margins never go negative).
                .mx_auto()
                .child(draw(picture, *width, *height))
                .into_any_element(),
            Some(Typeset::Failed(_)) => source_in_red(&found.tex).into_any_element(),
            Some(Typeset::TooLarge) => too_large(&found.tex).into_any_element(),
            None => div()
                .child(SharedString::from(found.tex.to_string()))
                .into_any_element(),
        };
        div()
            .id(("md-math-block", index))
            .test_support()
            .w_full()
            .my(px(self.body.font * 0.8))
            .overflow_x_scroll()
            .flex()
            // The formula's own width, at least the block's: the scroller
            // measures it.
            .child(div().flex().flex_none().min_w_full().child(content))
            .into_any_element()
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        let (index, found) = self.found(node)?;
        let params = Params::new(
            context.font_size(),
            window.scale_factor(),
            context.text_style().color,
        );
        let key = MathKey::new(found, params);
        match self.lookup(&key, cx).as_deref()? {
            Typeset::Drawn {
                picture,
                width,
                height,
                baseline,
            } => Some(
                InlineElement::new(
                    div()
                        .id(("md-math-inline", index))
                        .test_support()
                        .child(draw(picture, *width, *height)),
                )
                .with_baseline(px(*baseline)),
            ),
            Typeset::Failed(_) => Some(InlineElement::new(source_in_red(&found.tex))),
            Typeset::TooLarge => Some(InlineElement::new(too_large(&found.tex))),
        }
    }
}

#[cfg(test)]
mod tests {
    // Not a glob: GPUI's prelude brings its own `test` attribute.
    use super::{Arc, Found, MathCache, MathKey, Params, Typeset, Typesetter, MAX_FORMULAS};
    use crate::model::math_raster::{self, PAST_BUDGET};

    /// `57613bf34` (#110): a thread that panics while it holds the shared
    /// formula cache poisons its lock. The cache stays valid, so the next
    /// caller (a preview drawing on the UI thread) reads it instead of
    /// panicking in turn and taking the window down.
    #[test]
    fn a_panic_while_holding_the_cache_never_crashes_its_next_reader() {
        let cache = Arc::new(MathCache::default());
        let worker = cache.clone();
        let died = std::thread::spawn(move || {
            let _held = worker.formulas.lock();
            panic!("a typesetting job panicked holding the cache");
        })
        .join();
        assert!(died.is_err() && cache.formulas.is_poisoned());
        let probe = key("x", 16.);
        assert!(cache.get(&probe).is_none() && !cache.contains(&probe));
        assert!(!cache.holds("x") && cache.is_empty());
        assert_eq!((cache.retired_count(), cache.dropped_count()), (0, 0));
        assert!(cache.take_retired().is_empty());
    }

    fn key(tex: &str, font: f32) -> MathKey {
        let found = Found {
            tex: tex.into(),
            display: false,
            block: false,
            raw: format!("${tex}$"),
        };
        MathKey::new(
            &found,
            Params {
                font,
                scale: 2.0,
                color: [0, 0, 0, 255],
            },
        )
    }

    fn failed() -> Arc<Typeset> {
        Arc::new(Typeset::Failed("x".into()))
    }

    #[test]
    fn a_batch_is_one_size_and_takes_what_is_cached() {
        let mut math = Typesetter::default();
        let cache = MathCache::default();
        assert!(math.want(&key("a", 13.0)), "the first want schedules");
        assert!(!math.want(&key("b", 13.0)), "one job is scheduled");
        assert!(!math.want(&key("a", 13.0)), "asked once");
        math.want(&key("c", 20.0));
        cache.store(key("b", 13.0), failed());
        let batch = math.take_batch(&cache);
        assert_eq!(batch, vec![key("a", 13.0)]);
        assert!(math.held(&key("b", 13.0)).is_some(), "taken from the cache");
        // The heading-sized formula waits for the next job.
        assert_eq!(math.take_batch(&cache), vec![key("c", 20.0)]);
        math.fail(&[key("c", 20.0)], u64::MAX);
        assert!(matches!(
            math.held(&key("c", 20.0)).as_deref(),
            Some(Typeset::Failed(_))
        ));
        assert!(!math.want(&key("c", 20.0)), "a failure is not asked again");
        assert!(!math.want(&key("b", 13.0)), "nor what was given");
    }

    #[test]
    fn a_batch_holds_at_most_the_requests_limit() {
        let mut math = Typesetter::default();
        let cache = MathCache::default();
        for i in 0..MAX_FORMULAS + 3 {
            math.want(&key(&i.to_string(), 13.0));
        }
        assert_eq!(math.take_batch(&cache).len(), MAX_FORMULAS);
        assert_eq!(math.take_batch(&cache).len(), 3);
        assert!(math.is_idle());
    }

    #[test]
    fn a_failed_request_settles_the_batch_without_retrying() {
        let mut math = Typesetter::default();
        let keys: Vec<_> = (0..5).map(|i| key(&i.to_string(), 13.0)).collect();
        math.fail(&keys, u64::MAX);
        assert!(math.is_idle());
        for k in &keys {
            assert!(
                matches!(math.held(k).as_deref(), Some(Typeset::Failed(_))),
                "every formula settled as failed"
            );
        }
    }

    /// PV-a-R1: past the helper's request budget is too large to display,
    /// not KaTeX's error, and never cached.
    #[test]
    fn a_formula_past_the_helpers_budget_is_too_large_not_an_error() {
        let k = key("a", 13.0);
        let past = Typeset::from_answer(&k, Err(PAST_BUDGET.into()), &Default::default());
        assert!(matches!(past, Typeset::TooLarge));
        assert!(!past.cacheable());
        let katex =
            Typeset::from_answer(&k, Err("KaTeX parse error: x".into()), &Default::default());
        assert!(matches!(katex, Typeset::Failed(_)));
        assert!(katex.cacheable());
    }

    #[test]
    fn the_working_set_keeps_what_fits_and_marks_the_rest_too_large() {
        let mut math = Typesetter::default();
        let a = math.adopt(&key("a", 13.0), failed(), 100);
        assert!(matches!(&*a, Typeset::Failed(_)));
        let b = math.adopt(&key("b", 13.0), failed(), 100);
        assert!(matches!(&*b, Typeset::TooLarge), "64 + 64 > 100");
        let again = math.adopt(&key("a", 13.0), Arc::new(Typeset::TooLarge), 100);
        assert!(Arc::ptr_eq(&again, &a), "a held key keeps what it has");
    }

    /// A picture waits to leave the atlas once the cache and every preview
    /// let it go, whichever is last, and only then.
    #[test]
    fn a_picture_retires_when_its_last_holder_lets_go() {
        let cache = MathCache::new(1, 1 << 30);
        let drawn = |tex: &str| {
            let answer = math_raster::Drawn {
                frame: image::Frame::new(image::RgbaImage::new(2, 2)),
                baseline: 1.0,
            };
            Arc::new(Typeset::from_answer(
                &key(tex, 13.0),
                Ok(answer),
                &cache.retired,
            ))
        };
        let (mut one, mut two) = (Typesetter::default(), Typesetter::default());
        let a = drawn("a");
        one.adopt(&key("a", 13.0), a.clone(), u64::MAX);
        two.adopt(&key("a", 13.0), a.clone(), u64::MAX);
        cache.store(key("a", 13.0), a);
        cache.store(key("b", 13.0), drawn("b"));
        assert!(!cache.contains(&key("a", 13.0)), "evicted");
        assert_eq!(cache.retired_count(), 0, "both previews show it");
        one = Typesetter::default();
        assert_eq!(cache.retired_count(), 0, "one still shows it");
        two = Typesetter::default();
        assert_eq!(cache.retired_count(), 1);
        assert!(one.is_idle() && two.is_idle());
        cache.store(key("c", 13.0), drawn("c"));
        assert_eq!(cache.retired_count(), 2, "nothing showed `b`");
    }
}

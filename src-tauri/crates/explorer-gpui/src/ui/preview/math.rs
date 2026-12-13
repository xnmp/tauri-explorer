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
//! the preview sends what is asked in one job to the helper. A new file
//! drops the job (killing its child), so a file the selection passes over
//! is never typeset. Pictures are cached per expression (its TeX, style,
//! size, colour and scale) across files, so going back typesets nothing.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::text::{
    markdown_ast as mdast, InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext,
    MarkdownPlugin,
};
use gpui_kit::*;

use crate::domain::markdown_math::{placeholder, FormulaCache, Found, Placeholder, Prepared};
use crate::model::math_raster::{self, Formula, MathJob, Request, MAX_FORMULAS};
use crate::model::svg_worker::Outcome;
use crate::model::LockExt;
use crate::ui::app_state::AppState;
use crate::ui::preview::PreviewView;

/// `.katex { font-size: 1.21em }` (KaTeX's stylesheet).
const KATEX_EM: f32 = 1.21;
/// `throwOnError: false` shows the source in this colour.
const ERROR: u32 = 0xcc0000;
/// The most typeset formulas kept, and their pixels' bytes.
const MAX_ENTRIES: usize = 4096;
const MAX_BYTES: u64 = 128 << 20;
/// The most bytes of pictures one document holds (its working set).
const MAX_DOCUMENT_BYTES: u64 = 256 << 20;
/// The most of the helper's deadlines one document may spend: past it,
/// what still waits fails rather than holding the Document lane (and the
/// PDF pages behind it) for a deadline each (PV-a-R3).
pub const MAX_TIMEOUTS: usize = 4;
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

/// A typeset formula, in logical pixels.
pub enum Typeset {
    Drawn {
        image: Arc<RenderImage>,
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
    /// The helper's answer for `key`.
    fn from_answer(key: &MathKey, answer: math_raster::Typeset) -> Self {
        let scale = key.scale();
        match answer {
            Ok(drawn) => {
                let (w, h) = drawn.frame.buffer().dimensions();
                let image = Arc::new(RenderImage::new(vec![drawn.frame]));
                let height = h as f32 / scale;
                Typeset::Drawn {
                    image,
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
            Typeset::Drawn { image, .. } => {
                let size = image.size(0);
                u64::from(size.width.0.max(0) as u32) * u64::from(size.height.0.max(0) as u32) * 4
            }
            Typeset::Failed(_) | Typeset::TooLarge => 64,
        }
    }

    fn image(&self) -> Option<&Arc<RenderImage>> {
        match self {
            Typeset::Drawn { image, .. } => Some(image),
            _ => None,
        }
    }
}

/// Pictures nobody else holds, for a preview to drop from GPUI's atlas.
fn unheld(typesets: impl IntoIterator<Item = Arc<Typeset>>) -> Vec<Arc<RenderImage>> {
    typesets
        .into_iter()
        .filter(|t| Arc::strong_count(t) == 1)
        .filter_map(|t| t.image().cloned())
        .collect()
}

/// The typeset formulas every preview shares (`AppState::math`). Its
/// eviction only drops its own reference: a preview holds what it shows
/// (its working set, [`Wants`]), so nothing on screen is ever typeset again
/// because the cache let it go.
pub struct MathCache {
    inner: Mutex<CacheInner>,
    /// The most bytes one document's working set holds.
    document_budget: u64,
}

struct CacheInner {
    formulas: FormulaCache<MathKey, Arc<Typeset>>,
    /// Pictures no longer held, for a preview to drop from GPUI's atlas.
    retired: Vec<Arc<RenderImage>>,
    /// How many pictures have been sent out of GPUI's atlas.
    dropped: usize,
}

impl Default for MathCache {
    fn default() -> Self {
        Self::new(MAX_ENTRIES, MAX_BYTES)
    }
}

impl MathCache {
    pub fn new(max_entries: usize, max_bytes: u64) -> Self {
        Self {
            inner: Mutex::new(CacheInner {
                formulas: FormulaCache::new(max_entries, max_bytes),
                retired: Vec::new(),
                dropped: 0,
            }),
            document_budget: MAX_DOCUMENT_BYTES,
        }
    }

    /// The same, with each document's working set at most `bytes`.
    pub fn with_document_budget(self, bytes: u64) -> Self {
        Self {
            document_budget: bytes,
            ..self
        }
    }

    pub fn get(&self, key: &MathKey) -> Option<Arc<Typeset>> {
        self.inner.lock_or_recover().formulas.get(key).cloned()
    }

    pub fn contains(&self, key: &MathKey) -> bool {
        self.inner.lock_or_recover().formulas.contains(key)
    }

    /// Whether it holds `tex` typeset at any size.
    pub fn holds(&self, tex: &str) -> bool {
        let inner = self.inner.lock_or_recover();
        let held = inner.formulas.keys().any(|k| &*k.tex == tex);
        held
    }

    /// How many formulas it holds.
    pub fn len(&self) -> usize {
        self.inner.lock_or_recover().formulas.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn store(&self, key: MathKey, typeset: Arc<Typeset>) {
        let weight = typeset.weight();
        let mut inner = self.inner.lock_or_recover();
        let evicted = inner.formulas.insert(key, typeset, weight);
        let retired = unheld(evicted);
        inner.retired.extend(retired);
    }

    fn retire(&self, images: Vec<Arc<RenderImage>>) {
        self.inner.lock_or_recover().retired.extend(images);
    }

    /// The pictures to drop from GPUI's atlas, counted as dropped: every
    /// caller drops them.
    fn take_retired(&self) -> Vec<Arc<RenderImage>> {
        let mut inner = self.inner.lock_or_recover();
        let images = std::mem::take(&mut inner.retired);
        inner.dropped += images.len();
        images
    }

    /// How many pictures previews have dropped from GPUI's atlas.
    pub fn dropped_count(&self) -> usize {
        self.inner.lock_or_recover().dropped
    }

    /// How many pictures wait to leave GPUI's atlas (PV-a-R2: none once a
    /// preview has drawn, or been released, after letting them go).
    pub fn retired_count(&self) -> usize {
        self.inner.lock_or_recover().retired.len()
    }

    /// Drops the pictures no longer held from every window's atlas.
    pub fn drop_retired(&self, window: &mut Window, cx: &mut App) {
        for image in self.take_retired() {
            cx.drop_image(image, Some(window));
        }
    }
}

/// One preview's formulas: what it was given (its working set, which keeps
/// what it shows whatever the shared cache evicts) and what it asks for.
/// Shared with its plugins.
#[derive(Default)]
pub struct Wants {
    inner: Mutex<WantsInner>,
}

#[derive(Default)]
struct WantsInner {
    queue: Vec<MathKey>,
    /// Requests to send as they are: the halves of a request that failed.
    retries: VecDeque<Vec<MathKey>>,
    /// Queued or being typeset.
    known: HashSet<MathKey>,
    /// Every formula answered for this document: drawn, failed (its
    /// source shows; the next file retries it) or past the working set.
    /// Never asked for again.
    held: HashMap<MathKey, Arc<Typeset>>,
    /// The held pictures' bytes.
    bytes: u64,
    /// A job is due at the next turn of the event loop.
    scheduled: bool,
    /// Requests of this document killed at the helper's deadline.
    timeouts: usize,
}

impl Wants {
    /// Asks for `key`; whether a job must be scheduled for it.
    fn want(&self, key: &MathKey) -> bool {
        let mut inner = self.inner.lock_or_recover();
        if inner.held.contains_key(key) || !inner.known.insert(key.clone()) {
            return false;
        }
        inner.queue.push(key.clone());
        !std::mem::replace(&mut inner.scheduled, true)
    }

    /// What this document was given for `key`.
    fn held(&self, key: &MathKey) -> Option<Arc<Typeset>> {
        self.inner.lock_or_recover().held.get(key).cloned()
    }

    /// Keeps `typeset` for `key` within `budget` bytes in all, or
    /// [`Typeset::TooLarge`] past it; what is kept. A key already held
    /// keeps what it has.
    fn adopt(&self, key: &MathKey, typeset: Arc<Typeset>, budget: u64) -> Arc<Typeset> {
        self.inner.lock_or_recover().adopt(key, typeset, budget)
    }

    /// Lets go of everything held; the pictures nobody else holds.
    fn release(&self) -> Vec<Arc<RenderImage>> {
        let mut inner = self.inner.lock_or_recover();
        inner.bytes = 0;
        unheld(std::mem::take(&mut inner.held).into_values())
    }

    /// The next request: a retried half, or queued formulas of one group,
    /// up to [`MAX_FORMULAS`]; those the cache holds are taken from it.
    fn take_batch(&self, cache: &MathCache) -> Vec<MathKey> {
        let mut inner = self.inner.lock_or_recover();
        inner.scheduled = false;
        if let Some(retry) = inner.retries.pop_front() {
            return retry;
        }
        let queue = std::mem::take(&mut inner.queue);
        let mut batch: Vec<MathKey> = Vec::new();
        let mut rest = Vec::new();
        for key in queue {
            if let Some(typeset) = cache.get(&key) {
                inner.known.remove(&key);
                inner.adopt(&key, typeset, cache.document_budget);
            } else if batch
                .first()
                .is_none_or(|first| first.group() == key.group() && batch.len() < MAX_FORMULAS)
            {
                batch.push(key);
            } else {
                rest.push(key);
            }
        }
        inner.queue = rest;
        batch
    }

    /// `keys` were answered (or dropped).
    fn settle(&self, keys: &[MathKey]) {
        let mut inner = self.inner.lock_or_recover();
        for key in keys {
            inner.known.remove(key);
        }
    }

    /// A request of `keys` ended without an answer (`outcome`), so only
    /// the formula at fault should fail, as the WebView typesets each
    /// formula by itself. A crash is cheap to find: the halves are sent on
    /// their own. A child killed at its deadline is not (bisecting k hung
    /// formulas in N cost about k*log2(N/k) deadlines, PV-a-R3): after a
    /// timeout each formula is sent alone, and once a document has spent
    /// [`MAX_TIMEOUTS`] deadlines, nothing of it is sent again: what waits
    /// fails. A single formula fails.
    fn fail(&self, keys: Vec<MathKey>, outcome: Outcome, budget: u64) {
        let mut failed = Vec::new();
        {
            let mut inner = self.inner.lock_or_recover();
            let timed_out = outcome == Outcome::TimedOut;
            if timed_out {
                inner.timeouts += 1;
            }
            if timed_out && inner.timeouts >= MAX_TIMEOUTS {
                failed = keys;
                failed.extend(inner.retries.drain(..).flatten());
            } else if keys.len() <= 1 {
                failed = keys;
            } else if timed_out {
                for key in keys.into_iter().rev() {
                    inner.retries.push_front(vec![key]);
                }
            } else {
                let mut first = keys;
                let second = first.split_off(first.len() / 2);
                inner.retries.push_front(second);
                inner.retries.push_front(first);
            }
        }
        for key in &failed {
            let typeset = Typeset::Failed("The formula could not be typeset.".into());
            self.adopt(key, Arc::new(typeset), budget);
        }
        self.settle(&failed);
    }

    fn is_empty(&self) -> bool {
        let inner = self.inner.lock_or_recover();
        inner.queue.is_empty() && inner.retries.is_empty()
    }
}

impl WantsInner {
    fn adopt(&mut self, key: &MathKey, typeset: Arc<Typeset>, budget: u64) -> Arc<Typeset> {
        if let Some(held) = self.held.get(key) {
            return held.clone();
        }
        let weight = typeset.weight();
        let kept = if self.bytes.saturating_add(weight) > budget {
            Arc::new(Typeset::TooLarge)
        } else {
            self.bytes += weight;
            typeset
        };
        self.held.insert(key.clone(), kept.clone());
        kept
    }
}

/// A preview's math: what it asks for and the job typesetting it.
#[derive(Default)]
pub struct Typesetter {
    generation: u64,
    wants: Arc<Wants>,
    task: Option<Task<()>>,
    /// The document's formulas were asked for at these parameters.
    requested: Option<Params>,
    /// The document shown and its body text's parameters.
    document: Option<(Arc<Prepared>, Params)>,
}

impl Typesetter {
    /// The preview shows content `generation`: a new one drops the job
    /// (killing its child), what the last one asked for and what it held.
    pub fn sync(&mut self, generation: u64, cache: &MathCache) {
        if self.generation != generation {
            cache.retire(self.wants.release());
            *self = Self {
                generation,
                ..Self::default()
            };
        }
    }

    /// Whether no job runs or waits.
    pub fn is_idle(&self) -> bool {
        self.task.is_none() && self.wants.is_empty()
    }

    /// The preview is gone: what it held leaves the atlas, after the
    /// update that released it (a window drawing then is not in the
    /// window list), as the video player's frames do (PV-a-R2).
    pub fn release(&mut self, cache: &MathCache, cx: &mut App) {
        cache.retire(self.wants.release());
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
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub tex: String,
    pub display: bool,
    pub block: bool,
    pub state: State,
}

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
    /// Adds the math plugins to the shown document's `view`, and asks for
    /// its formulas at the body text's size and colour.
    pub(super) fn with_math(
        &mut self,
        view: gpui_kit::component::text::TextView,
        document: &Arc<Prepared>,
        body: Params,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::component::text::TextView {
        let cache = AppState::get(cx).math.clone();
        self.math.sync(self.generation, &cache);
        self.math.document = Some((document.clone(), body));
        if self.math.requested != Some(body) {
            // Another size, scale or colour: what was held is not shown.
            if self.math.requested.is_some() {
                cache.retire(self.math.wants.release());
            }
            self.math.requested = Some(body);
            for found in &document.formulas {
                let key = MathKey::new(found, body);
                match cache.get(&key) {
                    Some(typeset) => {
                        self.math.wants.adopt(&key, typeset, cache.document_budget);
                    }
                    None => {
                        self.math.wants.want(&key);
                    }
                }
            }
            self.typeset_math(cx);
        }
        cache.drop_retired(window, cx);
        let plugin = |block| MathPlugin {
            block,
            document: document.clone(),
            cache: cache.clone(),
            wants: self.math.wants.clone(),
            owner: cx.weak_entity(),
            body,
        };
        view.plugin(plugin(false)).plugin(plugin(true))
    }

    /// Sends what the plugins asked for to the helper, one job at a time.
    fn typeset_math(&mut self, cx: &mut Context<Self>) {
        if self.math.task.is_some() {
            return;
        }
        let Some(path) = self.subject().map(|s| s.path.clone()) else {
            return;
        };
        let state = AppState::get(cx);
        let cache = state.math.clone();
        let keys = self.math.wants.take_batch(&cache);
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
        let job = state
            .svg
            .run_reporting(Some(path.clone()), MathJob(Arc::new(request)));
        let wants = self.math.wants.clone();
        let generation = self.generation;
        self.math.task = Some(cx.spawn(async move |this, cx| {
            let answer = job.await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.math.task = None;
                // The selection left the file: what it typeset is dropped,
                // so a file passed over is never typeset (#1418).
                if !this.subject().is_some_and(|s| s.path == path) {
                    wants.settle(&keys);
                    return;
                }
                match answer {
                    Ok(answers) => {
                        for (key, answer) in keys.iter().zip(answers) {
                            let typeset = Arc::new(Typeset::from_answer(key, answer));
                            if typeset.cacheable() {
                                cache.store(key.clone(), typeset.clone());
                            }
                            wants.adopt(key, typeset, cache.document_budget);
                        }
                        wants.settle(&keys);
                    }
                    Err(outcome) => wants.fail(keys, outcome, cache.document_budget),
                }
                this.typeset_math(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    /// Whether no math job runs or waits.
    pub fn math_idle(&self) -> bool {
        self.math.is_idle()
    }

    /// The shown document's formulas at its body text's size and colour.
    pub fn math(&self, _: &App) -> Vec<Shown> {
        let Some((document, body)) = self.math.document.as_ref() else {
            return Vec::new();
        };
        document
            .formulas
            .iter()
            .map(|found| {
                let key = MathKey::new(found, *body);
                let state = match self.math.wants.held(&key).as_deref() {
                    Some(Typeset::Drawn {
                        image,
                        width,
                        height,
                        ..
                    }) => State::Drawn {
                        width: *width,
                        height: *height,
                        ink: image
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
    cache: Arc<MathCache>,
    wants: Arc<Wants>,
    owner: WeakEntity<PreviewView>,
    /// The body text's size and colour, for blocks.
    body: Params,
}

impl MathPlugin {
    /// The formula's picture or error, or `None` while it is asked for.
    /// What the document was given, else the cache's (kept in the
    /// document's working set from now on), else asked for once.
    fn lookup(&self, key: &MathKey, cx: &mut App) -> Option<Arc<Typeset>> {
        if let Some(typeset) = self.wants.held(key) {
            return Some(typeset);
        }
        if let Some(typeset) = self.cache.get(key) {
            return Some(self.wants.adopt(key, typeset, self.cache.document_budget));
        }
        if self.wants.want(key) {
            let owner = self.owner.clone();
            cx.defer(move |cx| {
                owner.update(cx, |view, cx| view.typeset_math(cx)).ok();
            });
        }
        None
    }

    fn found(&self, node: &MarkdownNode) -> Option<(usize, &Found)> {
        let index = *node.data::<usize>()?;
        Some((index, self.document.formulas.get(index)?))
    }
}

fn picture(image: &Arc<RenderImage>, width: f32, height: f32) -> Img {
    img(ImageSource::Render(image.clone()))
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
            (mdast::Node::InlineMath(math), false) => match placeholder(&math.value, true)? {
                Placeholder::Inline(index) => index,
                Placeholder::Block(_) => return None,
            },
            (mdast::Node::Math(math), true) => match placeholder(&math.value, false)? {
                Placeholder::Block(index) => index,
                Placeholder::Inline(_) => return None,
            },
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
                image,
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
                .child(picture(image, *width, *height))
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
                image,
                width,
                height,
                baseline,
            } => Some(
                InlineElement::new(
                    div()
                        .id(("md-math-inline", index))
                        .test_support()
                        .child(picture(image, *width, *height)),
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
    use super::{
        Arc, Found, MathCache, MathKey, Outcome, Params, Typeset, Wants, MAX_FORMULAS, MAX_TIMEOUTS,
    };
    use crate::model::math_raster::PAST_BUDGET;

    /// `57613bf34` (#110): a thread that panics while it holds the shared
    /// formula cache poisons its lock. The cache stays valid, so the next
    /// caller (a preview drawing on the UI thread) reads it instead of
    /// panicking in turn and taking the window down.
    #[test]
    fn a_panic_while_holding_the_cache_never_crashes_its_next_reader() {
        let cache = Arc::new(MathCache::default());
        let worker = cache.clone();
        let died = std::thread::spawn(move || {
            let _held = worker.inner.lock();
            panic!("a typesetting job panicked holding the cache");
        })
        .join();
        assert!(died.is_err() && cache.inner.is_poisoned());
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
        let wants = Wants::default();
        let cache = MathCache::default();
        assert!(wants.want(&key("a", 13.0)), "the first want schedules");
        assert!(!wants.want(&key("b", 13.0)), "one job is scheduled");
        assert!(!wants.want(&key("a", 13.0)), "asked once");
        wants.want(&key("c", 20.0));
        cache.store(key("b", 13.0), failed());
        let batch = wants.take_batch(&cache);
        assert_eq!(batch, vec![key("a", 13.0)]);
        assert!(
            wants.held(&key("b", 13.0)).is_some(),
            "taken from the cache"
        );
        // The heading-sized formula waits for the next job.
        assert_eq!(wants.take_batch(&cache), vec![key("c", 20.0)]);
        wants.fail(vec![key("c", 20.0)], Outcome::Failed, u64::MAX);
        assert!(matches!(
            wants.held(&key("c", 20.0)).as_deref(),
            Some(Typeset::Failed(_))
        ));
        assert!(!wants.want(&key("c", 20.0)), "a failure is not asked again");
        assert!(!wants.want(&key("b", 13.0)), "nor what was given");
    }

    #[test]
    fn a_batch_holds_at_most_the_requests_limit() {
        let wants = Wants::default();
        let cache = MathCache::default();
        for i in 0..MAX_FORMULAS + 3 {
            wants.want(&key(&i.to_string(), 13.0));
        }
        assert_eq!(wants.take_batch(&cache).len(), MAX_FORMULAS);
        assert_eq!(wants.take_batch(&cache).len(), 3);
        assert!(wants.is_empty());
    }

    #[test]
    fn a_failed_request_is_sent_again_in_halves() {
        let wants = Wants::default();
        let cache = MathCache::default();
        let keys: Vec<_> = (0..5).map(|i| key(&i.to_string(), 13.0)).collect();
        wants.fail(keys.clone(), Outcome::Failed, u64::MAX);
        assert_eq!(wants.take_batch(&cache), keys[..2]);
        assert_eq!(wants.take_batch(&cache), keys[2..]);
        assert!(wants.is_empty());
    }

    /// PV-a-R3: a request killed at the deadline is sent again one formula
    /// at a time, not bisected.
    #[test]
    fn a_timed_out_request_is_sent_again_one_formula_at_a_time() {
        let wants = Wants::default();
        let cache = MathCache::default();
        let keys: Vec<_> = (0..5).map(|i| key(&i.to_string(), 13.0)).collect();
        wants.fail(keys.clone(), Outcome::TimedOut, u64::MAX);
        for k in &keys {
            assert_eq!(wants.take_batch(&cache), vec![k.clone()]);
        }
        assert!(wants.is_empty());
    }

    /// PV-a-R3: a document spends at most [`MAX_TIMEOUTS`] deadlines; what
    /// still waits then fails without being sent.
    #[test]
    fn a_document_spends_a_bounded_number_of_deadlines() {
        let wants = Wants::default();
        let cache = MathCache::default();
        let keys: Vec<_> = (0..16).map(|i| key(&i.to_string(), 13.0)).collect();
        wants.fail(keys.clone(), Outcome::TimedOut, u64::MAX);
        let mut sent = 1;
        while !wants.is_empty() {
            let batch = wants.take_batch(&cache);
            sent += 1;
            // Every formula hangs.
            wants.fail(batch, Outcome::TimedOut, u64::MAX);
        }
        assert_eq!(sent, MAX_TIMEOUTS, "deadlines spent");
        for k in &keys {
            assert!(
                matches!(wants.held(k).as_deref(), Some(Typeset::Failed(_))),
                "every formula settled as failed"
            );
        }
    }

    /// PV-a-R1: past the helper's request budget is too large to display,
    /// not KaTeX's error, and never cached.
    #[test]
    fn a_formula_past_the_helpers_budget_is_too_large_not_an_error() {
        let k = key("a", 13.0);
        let past = Typeset::from_answer(&k, Err(PAST_BUDGET.into()));
        assert!(matches!(past, Typeset::TooLarge));
        assert!(!past.cacheable());
        let katex = Typeset::from_answer(&k, Err("KaTeX parse error: x".into()));
        assert!(matches!(katex, Typeset::Failed(_)));
        assert!(katex.cacheable());
    }

    #[test]
    fn the_working_set_keeps_what_fits_and_marks_the_rest_too_large() {
        let wants = Wants::default();
        let a = wants.adopt(&key("a", 13.0), failed(), 100);
        assert!(matches!(&*a, Typeset::Failed(_)));
        let b = wants.adopt(&key("b", 13.0), failed(), 100);
        assert!(matches!(&*b, Typeset::TooLarge), "64 + 64 > 100");
        let again = wants.adopt(&key("a", 13.0), Arc::new(Typeset::TooLarge), 100);
        assert!(Arc::ptr_eq(&again, &a), "a held key keeps what it has");
        assert!(wants.release().is_empty(), "no pictures");
        assert!(wants.held(&key("a", 13.0)).is_none());
    }
}

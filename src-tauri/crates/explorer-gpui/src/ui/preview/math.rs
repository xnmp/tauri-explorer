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

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::text::{
    markdown_ast as mdast, InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext,
    MarkdownPlugin,
};
use gpui_kit::*;

use crate::domain::markdown_math::{placeholder, FormulaCache, Found, Placeholder, Prepared};
use crate::model::math_raster::{self, Formula, MathJob, Request, MAX_FORMULAS};
use crate::ui::app_state::AppState;
use crate::ui::preview::PreviewView;

/// `.katex { font-size: 1.21em }` (KaTeX's stylesheet).
const KATEX_EM: f32 = 1.21;
/// `throwOnError: false` shows the source in this colour.
const ERROR: u32 = 0xcc0000;
/// The most typeset formulas kept, and their pixels' bytes.
const MAX_ENTRIES: usize = 4096;
const MAX_BYTES: u64 = 128 << 20;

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
    /// KaTeX's error: the source shows in red.
    Failed(SharedString),
}

/// The typeset formulas every preview shares (`AppState::math`).
pub struct MathCache {
    inner: Mutex<CacheInner>,
}

struct CacheInner {
    formulas: FormulaCache<MathKey, Arc<Typeset>>,
    /// Pictures evicted, for a preview to drop from GPUI's atlas.
    retired: Vec<Arc<RenderImage>>,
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
            }),
        }
    }

    pub fn get(&self, key: &MathKey) -> Option<Arc<Typeset>> {
        self.inner.lock().unwrap().formulas.get(key).cloned()
    }

    pub fn contains(&self, key: &MathKey) -> bool {
        self.inner.lock().unwrap().formulas.contains(key)
    }

    /// Whether it holds `tex` typeset at any size.
    pub fn holds(&self, tex: &str) -> bool {
        let inner = self.inner.lock().unwrap();
        let held = inner.formulas.keys().any(|k| &*k.tex == tex);
        held
    }

    /// How many formulas it holds.
    pub fn len(&self) -> usize {
        self.inner.lock().unwrap().formulas.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn store(&self, key: MathKey, answer: math_raster::Typeset) {
        let scale = key.scale();
        let (typeset, weight) = match answer {
            Ok(drawn) => {
                let (w, h) = drawn.frame.buffer().dimensions();
                let image = Arc::new(RenderImage::new(vec![drawn.frame]));
                let height = h as f32 / scale;
                let typeset = Typeset::Drawn {
                    image,
                    width: w as f32 / scale,
                    height,
                    // Within the picture, whose size is rounded: a baseline
                    // below it would make the text flow drop the picture.
                    baseline: (drawn.baseline / scale).clamp(0.0, height),
                };
                (typeset, u64::from(w) * u64::from(h) * 4)
            }
            Err(message) => (Typeset::Failed(message.into()), 64),
        };
        let mut inner = self.inner.lock().unwrap();
        let evicted = inner.formulas.insert(key, Arc::new(typeset), weight);
        for typeset in evicted {
            if let Typeset::Drawn { image, .. } = &*typeset {
                inner.retired.push(image.clone());
            }
        }
    }

    fn take_retired(&self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.inner.lock().unwrap().retired)
    }
}

/// The formulas one preview asks for, shared with its plugins.
#[derive(Default)]
pub struct Wants {
    inner: Mutex<WantsInner>,
}

#[derive(Default)]
struct WantsInner {
    queue: Vec<MathKey>,
    /// Queued or being typeset.
    known: HashSet<MathKey>,
    /// Whose job failed (the helper crashed or was killed at its
    /// deadline): their source shows, and the next file retries them.
    failed: HashSet<MathKey>,
    /// A job is due at the next turn of the event loop.
    scheduled: bool,
}

impl Wants {
    /// Asks for `key`; whether a job must be scheduled for it.
    fn want(&self, key: &MathKey) -> bool {
        let mut inner = self.inner.lock().unwrap();
        if inner.failed.contains(key) || !inner.known.insert(key.clone()) {
            return false;
        }
        inner.queue.push(key.clone());
        !std::mem::replace(&mut inner.scheduled, true)
    }

    fn failed(&self, key: &MathKey) -> bool {
        self.inner.lock().unwrap().failed.contains(key)
    }

    /// The next request: queued formulas of one group, up to
    /// [`MAX_FORMULAS`], the cached ones dropped.
    fn take_batch(&self, cache: &MathCache) -> Vec<MathKey> {
        let mut inner = self.inner.lock().unwrap();
        inner.scheduled = false;
        let queue = std::mem::take(&mut inner.queue);
        let (cached, queue): (Vec<_>, Vec<_>) = queue.into_iter().partition(|k| cache.contains(k));
        for key in &cached {
            inner.known.remove(key);
        }
        let Some(group) = queue.first().map(MathKey::group) else {
            return Vec::new();
        };
        let (mut batch, rest): (Vec<_>, Vec<_>) =
            queue.into_iter().partition(|k| k.group() == group);
        let over = batch.split_off(batch.len().min(MAX_FORMULAS));
        inner.queue = over.into_iter().chain(rest).collect();
        batch
    }

    fn settle(&self, keys: &[MathKey], failed: bool) {
        let mut inner = self.inner.lock().unwrap();
        for key in keys {
            inner.known.remove(key);
            if failed {
                inner.failed.insert(key.clone());
            }
        }
    }

    fn is_empty(&self) -> bool {
        self.inner.lock().unwrap().queue.is_empty()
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
    /// (killing its child) and what the last one asked for.
    pub fn sync(&mut self, generation: u64) {
        if self.generation != generation {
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
        for image in cache.take_retired() {
            cx.drop_image(image, Some(window));
        }
        self.math.sync(self.generation);
        self.math.document = Some((document.clone(), body));
        if self.math.requested != Some(body) {
            self.math.requested = Some(body);
            for found in &document.formulas {
                let key = MathKey::new(found, body);
                if !cache.contains(&key) {
                    self.math.wants.want(&key);
                }
            }
            self.typeset_math(cx);
        }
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
            .run(Some(path.clone()), MathJob(Arc::new(request)));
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
                    wants.settle(&keys, false);
                    return;
                }
                match answer {
                    Ok(answers) => {
                        for (key, answer) in keys.iter().zip(answers) {
                            cache.store(key.clone(), answer);
                        }
                        wants.settle(&keys, false);
                    }
                    Err(_) => wants.settle(&keys, true),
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
    pub fn math(&self, cx: &App) -> Vec<Shown> {
        let Some((document, body)) = self.math.document.as_ref() else {
            return Vec::new();
        };
        let cache = &AppState::get(cx).math;
        document
            .formulas
            .iter()
            .map(|found| {
                let key = MathKey::new(found, *body);
                let state = match cache.get(&key).as_deref() {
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
                    None if self.math.wants.failed(&key) => State::Failed(String::new()),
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
    fn lookup(&self, key: &MathKey, cx: &mut App) -> Option<Arc<Typeset>> {
        if let Some(typeset) = self.cache.get(key) {
            return Some(typeset);
        }
        if self.wants.failed(key) {
            return Some(Arc::new(Typeset::Failed(SharedString::default())));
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
        }
    }
}

#[cfg(test)]
mod tests {
    // Not a glob: GPUI's prelude brings its own `test` attribute.
    use super::{Found, MathCache, MathKey, Params, Wants, MAX_FORMULAS};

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

    #[test]
    fn a_batch_is_one_size_and_skips_what_is_cached() {
        let wants = Wants::default();
        let cache = MathCache::default();
        assert!(wants.want(&key("a", 13.0)), "the first want schedules");
        assert!(!wants.want(&key("b", 13.0)), "one job is scheduled");
        assert!(!wants.want(&key("a", 13.0)), "asked once");
        wants.want(&key("c", 20.0));
        cache.store(key("b", 13.0), Err("x".into()));
        let batch = wants.take_batch(&cache);
        assert_eq!(batch, vec![key("a", 13.0)]);
        // The heading-sized formula waits for the next job.
        assert_eq!(wants.take_batch(&cache), vec![key("c", 20.0)]);
        wants.settle(&[key("c", 20.0)], true);
        assert!(wants.failed(&key("c", 20.0)));
        assert!(!wants.want(&key("c", 20.0)), "a failure is not retried");
        assert!(
            wants.want(&key("b", 13.0)),
            "a cached key asked again is let through"
        );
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
}

//! The HTML preview: its page and zoom (#1332, #1352, #1361,
//! LB:html-preview-r1; `HtmlPreview.svelte`).
//!
//! The WebView shows a file's HTML in a sandboxed frame: no scripts, no
//! same-origin access, no remote subresources. The shell has the helper
//! child lay the document out with its CSS (Blitz, `model::html_raster`)
//! and draw the tiles near the viewport (`domain::html_tiles`), so file
//! markup never reaches the shell's process. Should the helper fail (no
//! binary, a crash, its deadline), the `TextView`'s HTML reader shows the
//! document's text instead, unstyled; it too runs no script and fetches
//! nothing (only `data:` images, `picture::document_source`). As the frame
//! does, the document is laid out as a desktop page and zoom scales it
//! (`domain::html_zoom`): Fit
//! shows the page in full, zooming in magnifies it and the viewport scrolls
//! sideways, about the visible centre (both ways: the page scrolls down
//! in painted pixels, which a zoom rescales). A reload of the same file
//! keeps the zoom; another file starts at Fit. The bar's buttons are Tab
//! stops that Enter and Space press, as `<button>`s.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{fit, pdf::ring, PreviewView};
use crate::domain::button_keys::{ButtonKeys, KeyOutcome};
use crate::domain::html_tiles::{self, Paint, Selection, Tile, Unit, TILE};
use crate::domain::html_zoom::{self, Zoom};
use crate::model::html_raster::{HtmlJob, Link, Request};
use crate::model::svg_worker::Outcome;
use crate::ui::app_state::AppState;
use crate::ui::theme::Tokens;

/// The page's default text size and body margin (a browser's).
const PAGE_FONT: f32 = 16.0;
const PAGE_MARGIN: f32 = 8.0;
/// How far a press moves, CSS pixels, before it selects rather than clicks.
const SELECT_SLOP: i32 = 4;
/// How often a selection dragged past the viewport scrolls it.
const AUTOSCROLL_FRAME: Duration = Duration::from_millis(16);

/// The preview's HTML zoom, kept across reloads of one file.
#[derive(Default)]
pub struct HtmlState {
    zoom: Zoom,
    /// The file the zoom belongs to.
    path: Option<String>,
    /// The viewport's sideways scroll.
    scroll: ScrollHandle,
    /// The page's downward scroll.
    page_scroll: ScrollHandle,
    /// After a zoom: where the visible centre was down the page (a
    /// fraction of its height), to scroll back to once the page is laid
    /// out at the new scale.
    anchor: Rc<Cell<Option<f32>>>,
    /// The viewport's width (design pixels) as last laid out.
    pane: Rc<Cell<f32>>,
    /// The bar's buttons' Tab stops, in [`CONTROLS`] order.
    controls: Vec<FocusHandle>,
    /// The buttons' Enter and Space, by [`CONTROLS`] index.
    keys: ButtonKeys<usize>,
    /// The viewport's height (design pixels) as last laid out.
    pane_height: Rc<Cell<f32>>,
    /// The page the helper draws.
    page: Page,
    /// The sheet's top left in the window, and logical pixels a CSS pixel
    /// of the page (both measured as the sheet is laid out), to turn a
    /// pointer position into the page's.
    sheet: Rc<Cell<Bounds<Pixels>>>,
    css: Rc<Cell<f32>>,
    /// The sheet holds the keyboard: Copy copies the selection.
    focus: Option<FocusHandle>,
    /// Where a press began, in the page's CSS pixels, while it is held, and
    /// what its click count selects around it.
    press: Option<([i32; 2], Unit)>,
    /// Where the held pointer is in the window.
    pointer: Option<Point<Pixels>>,
    /// The page scrolling under a selection dragged past its edge.
    autoscroll: Option<Task<()>>,
    /// The text selected (LB:html-preview-r3).
    selection: Option<Selection>,
    /// A link being opened.
    link_task: Option<Task<()>>,
}

/// The tiles of one paint of the page.
struct Painted {
    paint: Paint,
    /// The document's height (CSS pixels), once the helper has said.
    height: Option<f32>,
    /// The document's `<a href>` links and the text the paint's selection
    /// covers, as the helper answered them.
    links: Vec<Link>,
    text: Option<String>,
    /// The layer of the page's `position: fixed` boxes, a viewport's worth
    /// (LB:html-preview-r3), drawn at the viewport's top while the sheet
    /// scrolls under it.
    pinned: Option<Arc<RenderImage>>,
    tiles: HashMap<Tile, Arc<RenderImage>>,
}

impl Painted {
    fn new(paint: Paint) -> Self {
        Self {
            paint,
            height: None,
            links: Vec::new(),
            text: None,
            pinned: None,
            tiles: HashMap::new(),
        }
    }

    fn images(self) -> impl Iterator<Item = Arc<RenderImage>> {
        self.pinned.into_iter().chain(self.tiles.into_values())
    }
}

/// How the shown document is drawn.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtmlEngine {
    /// The helper has not answered yet: the page is blank, as the frame
    /// is until it has laid out.
    Pending,
    /// The helper's tiles.
    Page,
    /// The helper could not draw it: the reader's text.
    Reader,
}

/// The helper's page of the shown document (LB:html-preview-r1).
#[derive(Default)]
struct Page {
    /// The preview content (load generation) it shows.
    generation: u64,
    source: Option<Arc<str>>,
    current: Option<Painted>,
    /// The last paint's tiles, drawn under the current ones until those
    /// cover the view (a zoom or resize does not flash white).
    stale: Option<Painted>,
    /// Tiles asked for and not answered.
    asked: Vec<Tile>,
    /// The job drawing them: dropping it kills its child.
    task: Option<Task<()>>,
    /// The helper could not draw this document.
    failed: bool,
    /// It was killed at its deadline: a reload of the same file goes
    /// straight to the reader rather than holding the shared Document lane
    /// (PDF pages and math in every window) for another deadline.
    timed_out: bool,
    /// Pictures to drop from GPUI's atlas at the next render.
    retired: Vec<Arc<RenderImage>>,
    /// The scroll offsets (logical pixels) the tiles were last asked for.
    asked_at: Rc<Cell<Point<Pixels>>>,
}

impl Page {
    fn retire(&mut self, painted: Option<Painted>) {
        if let Some(painted) = painted {
            self.retired.extend(painted.images());
        }
    }

    /// Draws `painted` under the next paint until that covers the view,
    /// letting go of the stale paint it replaces; a paint with no tiles yet
    /// (none, a reload of the same file, a zoom or resize frame whose tiles
    /// have not landed) leaves the stale one drawn.
    fn keep_under(&mut self, painted: Option<Painted>) {
        match painted {
            Some(painted) if !painted.tiles.is_empty() => {
                let stale = self.stale.replace(painted);
                self.retire(stale);
            }
            empty => self.retire(empty),
        }
    }

    /// Lets go of everything, its job (killing its child) and its tiles,
    /// which it returns: the page is not shown any more.
    fn release(&mut self) -> Vec<Arc<RenderImage>> {
        let page = std::mem::take(self);
        let mut images = page.retired;
        images.extend(
            page.current
                .into_iter()
                .chain(page.stale)
                .flat_map(Painted::images),
        );
        images
    }

    /// Lets go of everything for another document; `keep` keeps the
    /// current tiles as stale ones (a reload of the same file).
    fn reset(&mut self, generation: u64, source: Arc<str>, keep: bool) {
        let current = self.current.take();
        if !keep {
            let stale = self.stale.take();
            self.retire(stale);
            self.retire(current);
        } else if current.is_some() {
            // What is drawn now stays under the new page; with nothing
            // drawn yet, the last paint does.
            self.keep_under(current);
        }
        self.generation = generation;
        self.source = Some(source);
        self.asked.clear();
        self.task = None;
        self.timed_out &= keep;
        self.failed = self.timed_out;
    }
}

/// What tests see of the helper's page.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, PartialEq)]
pub struct HtmlPageInfo {
    pub engine: HtmlEngine,
    pub paint: Option<Paint>,
    /// The document's height, CSS pixels.
    pub height: Option<f32>,
    /// The tiles held, with their sizes (device pixels).
    pub tiles: Vec<(Tile, (u32, u32))>,
    /// The last paint's tiles still drawn under these.
    pub stale: usize,
    /// The paint those were drawn at.
    pub stale_paint: Option<Paint>,
}

/// A button of the HTML zoom bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtmlControl {
    ZoomOut,
    ZoomIn,
    Fit,
    Actual,
    Fullscreen,
}

const CONTROLS: [HtmlControl; 5] = [
    HtmlControl::ZoomOut,
    HtmlControl::ZoomIn,
    HtmlControl::Fit,
    HtmlControl::Actual,
    HtmlControl::Fullscreen,
];

impl PreviewView {
    /// Gives the keyboard to a bar button.
    #[cfg(any(test, feature = "test-support"))]
    pub fn focus_html_control(&self, control: HtmlControl, window: &mut Window, cx: &mut App) {
        if let Some(i) = CONTROLS.iter().position(|c| *c == control) {
            if let Some(handle) = self.html.controls.get(i) {
                handle.focus(window, cx);
            }
        }
    }

    /// Whether a bar button holds the keyboard.
    #[cfg(any(test, feature = "test-support"))]
    pub fn html_control_focused(&self, window: &Window) -> bool {
        self.html.controls.iter().any(|h| h.is_focused(window))
    }

    /// The zoom choice shown, and the viewport width it was measured at.
    #[cfg(any(test, feature = "test-support"))]
    pub fn html_zoom(&self) -> (Zoom, f32) {
        (self.html.zoom, self.html.pane.get())
    }

    /// The helper's page of the shown document.
    #[cfg(any(test, feature = "test-support"))]
    pub fn html_page(&self) -> HtmlPageInfo {
        let page = &self.html.page;
        let engine = if page.failed {
            HtmlEngine::Reader
        } else if page
            .current
            .as_ref()
            .is_some_and(|c| c.height.is_some() || !c.tiles.is_empty())
        {
            HtmlEngine::Page
        } else {
            HtmlEngine::Pending
        };
        let mut tiles: Vec<(Tile, (u32, u32))> = page
            .current
            .iter()
            .flat_map(|c| c.tiles.iter())
            .map(|(t, image)| {
                let size = image.size(0);
                (
                    *t,
                    (size.width.0.max(0) as u32, size.height.0.max(0) as u32),
                )
            })
            .collect();
        tiles.sort();
        HtmlPageInfo {
            engine,
            paint: page.current.as_ref().map(|c| c.paint),
            height: page.current.as_ref().and_then(|c| c.height),
            tiles,
            stale: page.stale.as_ref().map_or(0, |s| s.tiles.len()),
            stale_paint: page.stale.as_ref().map(|s| s.paint),
        }
    }

    /// The page's pixel (RGBA) at `(x, y)` CSS pixels, from the tiles held.
    #[cfg(any(test, feature = "test-support"))]
    pub fn html_pixel(&self, x: f32, y: f32) -> Option<[u8; 4]> {
        let current = self.html.page.current.as_ref()?;
        let (px, py) = (x * current.paint.scale, y * current.paint.scale);
        if !(px >= 0.0 && py >= 0.0) {
            return None;
        }
        let tile = Tile {
            row: (py / TILE as f32) as u32,
            col: (px / TILE as f32) as u32,
        };
        let image = current.tiles.get(&tile)?;
        let size = image.size(0);
        let (tx, ty) = (px as u32 - tile.col * TILE, py as u32 - tile.row * TILE);
        let (w, h) = (size.width.0 as u32, size.height.0 as u32);
        if tx >= w || ty >= h {
            return None;
        }
        let bytes = image.as_bytes(0)?;
        let at = ((ty * w + tx) * 4) as usize;
        let p = bytes.get(at..at + 4)?;
        Some([p[2], p[1], p[0], p[3]])
    }

    /// Scrolls the page to `top` logical pixels down, as the wheel would.
    pub fn scroll_html_page(&mut self, top: f32, cx: &mut Context<Self>) {
        let scroll = &self.html.page_scroll;
        let top = top.clamp(0.0, f32::from(scroll.max_offset().y).max(0.0));
        scroll.set_offset(point(scroll.offset().x, px(-top)));
        cx.notify();
    }

    /// How far the page is scrolled down, in the page's CSS pixels.
    #[cfg(any(test, feature = "test-support"))]
    pub fn html_scroll_top(&self) -> f32 {
        -f32::from(self.html.page_scroll.offset().y) / self.html.css.get().max(0.001)
    }

    /// The pixel (RGBA) of the fixed boxes' layer at `(x, y)` viewport CSS
    /// pixels; `None` when the page has none there.
    #[cfg(any(test, feature = "test-support"))]
    pub fn html_pinned_pixel(&self, x: f32, y: f32) -> Option<[u8; 4]> {
        let current = self.html.page.current.as_ref()?;
        let image = current.pinned.as_ref()?;
        let (px, py) = (
            (x * current.paint.scale) as u32,
            (y * current.paint.scale) as u32,
        );
        let size = image.size(0);
        if x < 0.0 || y < 0.0 || px >= size.width.0 as u32 || py >= size.height.0 as u32 {
            return None;
        }
        let at = ((py * size.width.0 as u32 + px) * 4) as usize;
        let p = image.as_bytes(0)?.get(at..at + 4)?;
        Some([p[2], p[1], p[0], p[3]])
    }

    /// The tiles held (the current paint's and the last one's), as GPUI
    /// draws them: tests look them up in the window's atlas.
    #[cfg(any(test, feature = "test-support"))]
    pub fn html_tile_images(&self) -> Vec<Arc<RenderImage>> {
        let page = &self.html.page;
        page.current
            .iter()
            .chain(&page.stale)
            .flat_map(|p| p.pinned.iter().chain(p.tiles.values()).cloned())
            .collect()
    }

    /// The page is not shown any more (another file, the preview hidden or
    /// released): its job stops and its tiles leave GPUI's atlas after
    /// this update, as math's pictures do (PV-a-R2). A hidden preview is
    /// not drawn, so `render_html` cannot.
    pub(super) fn release_html_page(&mut self, cx: &mut App) {
        let images = self.html.page.release();
        if images.is_empty() {
            return;
        }
        cx.defer(move |cx| {
            for image in images {
                cx.drop_image(image, None);
            }
        });
    }

    /// Whether no page job runs.
    #[cfg(any(test, feature = "test-support"))]
    pub fn html_idle(&self) -> bool {
        self.html.page.task.is_none()
    }

    /// The document of `source` for the content shown now: a new
    /// generation starts its page afresh (a reload of the same file keeps
    /// the last tiles under the new ones).
    fn sync_html_page(&mut self, source: &str, same_file: bool) {
        if self.html.page.source.is_none() || self.html.page.generation != self.generation {
            self.html
                .page
                .reset(self.generation, Arc::from(source), same_file);
        }
    }

    /// Asks the helper for the tiles the view needs at `paint`, one job
    /// at a time; lets go of the farthest past the cap and of the stale
    /// paint once the current covers the view.
    fn draw_html_page(&mut self, paint: Paint, view: [f32; 4], cx: &mut Context<Self>) {
        let page = &mut self.html.page;
        if page.failed {
            return;
        }
        if page.current.as_ref().is_none_or(|c| c.paint != paint) {
            let current = page.current.take();
            let same_layout = current
                .as_ref()
                .is_some_and(|c| c.paint.same_layout(&paint));
            let current_height = current.as_ref().and_then(|c| c.height);
            page.keep_under(current);
            // A job still drawing the last paint goes on (a zoom or resize
            // restarting it would restart its deadline too): once it lands
            // the latest paint is asked for.
            let mut painted = Painted::new(paint);
            // Only the selection changed: the document is as tall as it was,
            // so the sheet keeps its height (and the scroll its place).
            painted.height = current_height.filter(|_| same_layout);
            page.current = Some(painted);
        }
        let Some(current) = page.current.as_mut() else {
            return;
        };
        let wanted = html_tiles::wanted(&paint, current.height, view);
        let held: Vec<Tile> = current.tiles.keys().copied().collect();
        let gone = html_tiles::evict(&held, &wanted, html_tiles::MAX_HELD);
        let mut retired: Vec<Arc<RenderImage>> = gone
            .iter()
            .filter_map(|t| current.tiles.remove(t))
            .collect();
        let covered = current.height.is_some()
            && wanted.iter().all(|t| {
                current.tiles.contains_key(t)
                    || current
                        .paint
                        .tile_size(current.height.unwrap_or(0.0), *t)
                        .is_none()
            });
        let next = html_tiles::next_request(&wanted, |t| {
            current.tiles.contains_key(t) || page.asked.contains(t)
        });
        page.retired.append(&mut retired);
        if covered {
            let stale = page.stale.take();
            page.retire(stale);
        }
        if page.task.is_some() || next.is_empty() {
            return;
        }
        let Some(source) = page.source.clone() else {
            return;
        };
        let path = self.subject().map(|s| s.path.clone());
        let request = Request {
            source,
            paint,
            tiles: next.clone(),
        };
        let job = AppState::get(cx)
            .svg
            .run_reporting(path, HtmlJob(Arc::new(request)));
        let page = &mut self.html.page;
        page.asked = next;
        let generation = page.generation;
        page.task = Some(cx.spawn(async move |this, cx| {
            let answer = job.await;
            this.update(cx, |this, cx| {
                let page = &mut this.html.page;
                if page.generation != generation {
                    return;
                }
                page.task = None;
                page.asked.clear();
                match answer {
                    Ok(Ok(drawn)) => {
                        // Another paint since: these go under it, as the
                        // last paint's, if that is still drawn.
                        let painted = [page.current.as_mut(), page.stale.as_mut()]
                            .into_iter()
                            .flatten()
                            .find(|c| c.paint == paint);
                        let (links, text) = (drawn.links, drawn.text);
                        let pinned = drawn
                            .pinned
                            .map(|frame| Arc::new(RenderImage::new(vec![frame])));
                        let tiles = drawn
                            .tiles
                            .into_iter()
                            .map(|(tile, frame)| (tile, Arc::new(RenderImage::new(vec![frame]))));
                        if let Some(painted) = painted {
                            painted.height = Some(drawn.height);
                            painted.links = links;
                            painted.text = text;
                            if let Some(old) = std::mem::replace(&mut painted.pinned, pinned) {
                                page.retired.push(old);
                            }
                            for (tile, image) in tiles {
                                if let Some(old) = painted.tiles.insert(tile, image) {
                                    page.retired.push(old);
                                }
                            }
                        } else if page.current.as_ref().is_some_and(|c| {
                            html_tiles::better_underlay(
                                &paint,
                                &c.paint,
                                page.stale.as_ref().map(|s| &s.paint),
                            )
                        }) {
                            // A zoom moved on while it drew: its tiles go
                            // under the latest paint, not to waste.
                            let landed = Painted {
                                paint,
                                height: Some(drawn.height),
                                links,
                                text,
                                pinned,
                                tiles: tiles.collect(),
                            };
                            page.keep_under(Some(landed));
                        }
                    }
                    // Dropped, as nobody shows the file any more: a later
                    // render asks again if it does.
                    Err(Outcome::Superseded) => {}
                    // Blitz refused it, the child failed or was killed at
                    // its deadline: the reader shows the text.
                    Ok(Err(_)) | Err(_) => {
                        page.failed = true;
                        page.timed_out = matches!(answer, Err(Outcome::TimedOut));
                        let current = page.current.take();
                        page.retire(current);
                        let stale = page.stale.take();
                        page.retire(stale);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// The HTML document `view` of the file at `path` under its zoom
    /// controls.
    pub(super) fn render_html(
        &mut self,
        path: Option<String>,
        source: &str,
        view: AnyElement,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let same_file = self.html.path == path;
        if self.html.path != path {
            self.html.zoom = Zoom::Fit;
            self.html.path = path;
            self.html.scroll.set_offset(point(px(0.), px(0.)));
            self.html.page_scroll.set_offset(point(px(0.), px(0.)));
            self.html.selection = None;
            self.html_release();
        }
        if self.html.focus.is_none() {
            self.html.focus = Some(cx.focus_handle());
        }
        if self.html.controls.is_empty() {
            self.html.controls = CONTROLS
                .iter()
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect();
        }
        // A bar button that lost focus drops its armed Space.
        let controls = &self.html.controls;
        self.html.keys =
            crate::ui::button_focus(std::mem::take(&mut self.html.keys), window, |&i| {
                controls.get(i).is_some_and(|h| h.is_focused(window))
            });
        let zoom = self.html.zoom;
        let pane = self.html.pane.get();
        let unit = tk.scale;
        self.sync_html_page(source, same_file);
        // The page at this zoom, once the viewport is measured: its layout
        // width and height (CSS pixels) and the device pixels a CSS pixel.
        let frame = html_zoom::frame(zoom, pane);
        let pane_height = self.html.pane_height.get();
        let device = window.scale_factor();
        let paint = (pane > 0.0 && pane_height > 0.0).then(|| {
            html_tiles::paint(
                frame.width,
                pane_height / frame.scale,
                frame.scale * unit,
                device,
            )
        });
        let paint = paint.map(|p| Paint {
            selection: self.html.selection,
            ..p
        });
        if let Some(paint) = paint {
            // The view in the paint's device pixels.
            let to_paint = paint.scale / (frame.scale * unit);
            let x = -f32::from(self.html.scroll.offset().x);
            let y = -f32::from(self.html.page_scroll.offset().y);
            self.html.page.asked_at.set(point(px(x), px(y)));
            let view = [
                x * to_paint,
                y * to_paint,
                pane * unit * to_paint,
                pane_height * unit * to_paint,
            ];
            self.draw_html_page(paint, view, cx);
        }
        for image in std::mem::take(&mut self.html.page.retired) {
            cx.drop_image(image, Some(window));
        }
        let reader = self.html.page.failed;
        let tiles = self.html_tiles(frame.scale * unit);
        let links = self.html_links(frame.scale * unit, false, cx);
        let pinned = self.html_pinned(frame.scale * unit, cx);
        self.html.css.set(frame.scale * unit);
        let sheet_bounds = self.html.sheet.clone();
        let focus = self.html.focus.clone();
        let weak_drag = cx.entity().downgrade();
        let pointer = (
            cx.listener(|this, e: &MouseDownEvent, window, cx| this.html_press(e, window, cx)),
            // The platform's Copy chord, from the sheet that holds the
            // keyboard: the pane's Copy (files) is not bound out here.
            cx.listener(|this, e: &KeyDownEvent, _, cx| {
                let k = &e.keystroke;
                if k.modifiers.secondary(cx)
                    && !k.modifiers.shift
                    && !k.modifiers.alt
                    && k.key == "c"
                    && this.html_copy(cx)
                {
                    cx.stop_propagation();
                }
            }),
        );
        let page_height = self
            .html
            .page
            .current
            .as_ref()
            .and_then(|c| c.height)
            .map(|h| h * frame.scale * unit);
        let asked_at = self.html.page.asked_at.clone();
        let measured_height = self.html.pane_height.clone();
        let measured = self.html.pane.clone();
        let scroll = self.html.scroll.clone();
        let scroll_x = self.html.scroll.clone();
        let page_scroll = self.html.page_scroll.clone();
        let anchor = self.html.anchor.clone();
        let weak = cx.entity().downgrade();
        let surface = fit::fit_to_bounds(move |bounds, _, cx| {
            let width = f32::from(bounds.size.width) / unit;
            let height = f32::from(bounds.size.height) / unit;
            if (measured.get() - width).abs() > 0.01
                || (measured_height.get() - height).abs() > 0.01
            {
                measured.set(width);
                measured_height.set(height);
                // The controls catch up after this frame, which already
                // lays the page out for the new width.
                let weak = weak.clone();
                cx.defer(move |cx| {
                    weak.update(cx, |_, cx| cx.notify()).ok();
                });
            }
            let frame = html_zoom::frame(zoom, width);
            let s = frame.scale;
            let page = div()
                .id("html-viewport")
                .test_support()
                .w(bounds.size.width)
                .h(bounds.size.height)
                .overflow_x_scroll()
                .track_scroll(&scroll)
                // `.html-viewport { background: white }`: a page draws on
                // white in its default black text.
                .bg(white())
                .text_color(black())
                .child(
                    // `.html-canvas`, floored so a fractional Fit width
                    // raises no scrollbar.
                    div()
                        .id("html-canvas")
                        .test_support()
                        .flex_none()
                        .relative()
                        .w(px(frame.painted_width.floor() * unit))
                        .h_full()
                        .child(if reader {
                            div()
                                .id("preview-html")
                                .test_support()
                                .size_full()
                                .overflow_y_scroll()
                                .track_scroll(&page_scroll)
                                .p(px(PAGE_MARGIN * s * unit))
                                .text_size(px(PAGE_FONT * s * unit))
                                // A page of its own (the WebView's iframe):
                                // the app's body tracking stops at it.
                                .letter_spacing(px(0.))
                                .child(view)
                        } else {
                            // The helper's tiles, placed on a sheet as tall
                            // as the document (the viewport until known).
                            let (down, run) = pointer;
                            div()
                                .id("preview-html")
                                .test_support()
                                .aria_label("HTML preview")
                                .size_full()
                                .overflow_y_scroll()
                                .track_scroll(&page_scroll)
                                .child(
                                    div()
                                        .id("html-page")
                                        .test_support()
                                        .relative()
                                        .w_full()
                                        .h(px(page_height.unwrap_or(f32::from(bounds.size.height))))
                                        .cursor_text()
                                        .when_some(focus, |d, h| d.track_focus(&h))
                                        .on_mouse_down(MouseButton::Left, down)
                                        .on_key_down(run)
                                        .child(
                                            // The sheet's place, and window-level
                                            // pointer listeners: a drag goes on
                                            // past the viewport's edge, and its
                                            // release ends it wherever it lands.
                                            canvas(
                                                move |bounds, _, _| sheet_bounds.set(bounds),
                                                move |_, _, window, _| {
                                                    let weak = weak_drag.clone();
                                                    window.on_mouse_event(
                                                        move |e: &MouseMoveEvent, phase, _, cx| {
                                                            if phase == DispatchPhase::Capture {
                                                                let _ = weak.update(cx, |p, cx| {
                                                                    p.html_drag(e, cx)
                                                                });
                                                            }
                                                        },
                                                    );
                                                    let weak = weak_drag.clone();
                                                    window.on_mouse_event(
                                                        move |e: &MouseUpEvent, phase, _, cx| {
                                                            if phase == DispatchPhase::Capture
                                                                && e.button == MouseButton::Left
                                                            {
                                                                let _ = weak.update(cx, |p, _| {
                                                                    p.html_release()
                                                                });
                                                            }
                                                        },
                                                    );
                                                },
                                            )
                                            .absolute()
                                            .top_0()
                                            .left_0()
                                            .size_0(),
                                        )
                                        .children(tiles)
                                        .children(links),
                                )
                        })
                        .when(!reader, |d| d.child(pinned)),
                )
                // Laid out after the page: its height at the new scale is
                // known, and the visible centre goes back down to where it
                // was (the frame after shows it there).
                .child(
                    canvas(
                        move |_, _, cx| {
                            // Scrolled a good way from where the tiles were
                            // asked for: render again to ask for more.
                            let at = point(-scroll_x.offset().x, -page_scroll.offset().y);
                            let asked = asked_at.get();
                            let moved = (at.x - asked.x).abs().max((at.y - asked.y).abs());
                            if !reader && moved > px(TILE as f32 / 8.0) {
                                asked_at.set(at);
                                let weak = weak.clone();
                                cx.defer(move |cx| {
                                    weak.update(cx, |_, cx| cx.notify()).ok();
                                });
                            }
                            let Some(fraction) = anchor.take() else {
                                return;
                            };
                            let viewport = f32::from(page_scroll.bounds().size.height);
                            let tall = f32::from(page_scroll.max_offset().y) + viewport;
                            let top = (fraction * tall - viewport / 2.0)
                                .clamp(0.0, (tall - viewport).max(0.0));
                            let now = -f32::from(page_scroll.offset().y);
                            if (now - top).abs() > 0.5 {
                                page_scroll.set_offset(point(page_scroll.offset().x, px(-top)));
                                let weak = weak.clone();
                                cx.defer(move |cx| {
                                    weak.update(cx, |_, cx| cx.notify()).ok();
                                });
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_0(),
                );
            (bounds.origin, page.into_any_element())
        })
        .flex_1()
        .min_h_0()
        .w_full();
        div()
            .id("html-preview")
            .test_support()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.html_controls(zoom, pane, tk, window, cx))
            .child(surface)
            .into_any_element()
    }

    /// A press on the page: a selection starts where it lands (a double
    /// click selects its word, a triple click its paragraph), and the last
    /// one goes (a click clears it, as in a browser).
    fn html_press(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = &self.html.focus {
            focus.focus(window, cx);
        }
        let unit = match e.click_count {
            0 | 1 => Unit::Char,
            2 => Unit::Word,
            _ => Unit::Block,
        };
        // The WebView's page is a frame: a double click inside it is its
        // own and does not reach the pane's fullscreen gesture.
        if e.click_count == 2 {
            self.link_clicked.store(true, Ordering::Relaxed);
        }
        let at = self.html_point(e.position);
        self.html.press = Some((at, unit));
        self.html.pointer = Some(e.position);
        let selection =
            (unit != Unit::Char).then(|| Selection::new([at[0], at[1], at[0], at[1]], unit));
        if selection != self.html.selection {
            self.html.selection = selection;
            cx.notify();
        }
    }

    /// The pointer moved anywhere in the window with the press held: the
    /// selection runs from where it began to here, and the page scrolls
    /// while it is past the viewport's top or bottom.
    fn html_drag(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.html.press.is_none() {
            return;
        }
        if e.pressed_button != Some(MouseButton::Left) {
            self.html_release();
            return;
        }
        self.html.pointer = Some(e.position);
        self.html_extend(cx);
        self.html_autoscroll(cx);
    }

    /// Runs the selection from the press to the pointer (kept within the
    /// viewport, so past an edge it reaches that edge's text). Not for a few
    /// pixels of a click, unless a double or triple click grows it.
    fn html_extend(&mut self, cx: &mut Context<Self>) {
        let (Some(([ax, ay], unit)), Some(pointer)) = (self.html.press, self.html.pointer) else {
            return;
        };
        let [fx, fy] = self.html_point(self.html_within_view(pointer));
        let moved = (fx - ax).abs().max((fy - ay).abs()) >= SELECT_SLOP;
        let selection =
            (moved || unit != Unit::Char).then(|| Selection::new([ax, ay, fx, fy], unit));
        if selection != self.html.selection {
            self.html.selection = selection;
            cx.notify();
        }
    }

    /// While the held pointer is past the viewport's top or bottom the page
    /// scrolls toward it, faster the further out, and the selection follows.
    fn html_autoscroll(&mut self, cx: &mut Context<Self>) {
        if self.html.autoscroll.is_some() || self.html_past_view(cx) == 0.0 {
            return;
        }
        self.html.autoscroll = Some(cx.spawn(async move |this, cx| {
            let mut last = cx.background_executor().now();
            loop {
                cx.background_executor().timer(AUTOSCROLL_FRAME).await;
                let now = cx.background_executor().now();
                let elapsed = now.duration_since(last).as_secs_f32().min(0.032);
                last = now;
                let go_on = this
                    .update(cx, |this, cx| this.html_autoscroll_step(elapsed, cx))
                    .unwrap_or(false);
                if !go_on {
                    break;
                }
            }
            let _ = this.update(cx, |this, _| this.html.autoscroll = None);
        }));
    }

    /// One frame of it; false once the pointer is back in or the page ends.
    fn html_autoscroll_step(&mut self, elapsed: f32, cx: &mut Context<Self>) -> bool {
        let past = self.html_past_view(cx);
        if self.html.press.is_none() || past == 0.0 {
            return false;
        }
        let scroll = &self.html.page_scroll;
        let from = -f32::from(scroll.offset().y);
        let to = (from
            + past.signum()
                * html_tiles::drag_scroll_speed(past.abs())
                * Tokens::get(cx).scale
                * elapsed)
            .clamp(0.0, f32::from(scroll.max_offset().y).max(0.0));
        scroll.set_offset(point(scroll.offset().x, px(-to)));
        self.html_extend(cx);
        cx.notify();
        to != from
    }

    /// How far (design pixels, negative above) the held pointer is past the
    /// viewport's top or bottom; zero inside it.
    fn html_past_view(&self, cx: &App) -> f32 {
        let (Some(pointer), view) = (self.html.pointer, self.html.page_scroll.bounds()) else {
            return 0.0;
        };
        let past = if pointer.y < view.top() {
            pointer.y - view.top()
        } else if pointer.y > view.bottom() {
            pointer.y - view.bottom()
        } else {
            return 0.0;
        };
        f32::from(past) / Tokens::get(cx).scale
    }

    /// `at` moved into the viewport.
    fn html_within_view(&self, at: Point<Pixels>) -> Point<Pixels> {
        let (x, y) = (self.html.scroll.bounds(), self.html.page_scroll.bounds());
        point(
            at.x.max(x.left()).min(x.right() - px(1.0)),
            at.y.max(y.top()).min(y.bottom() - px(1.0)),
        )
    }

    /// A press or a drag ends: the pointer is let go.
    fn html_release(&mut self) {
        self.html.press = None;
        self.html.pointer = None;
        self.html.autoscroll = None;
    }

    /// A window position in the page's CSS pixels. Down the page it follows
    /// the scroll as it is now, not as the sheet was last painted.
    fn html_point(&self, at: Point<Pixels>) -> [i32; 2] {
        let origin = self.html.sheet.get().origin;
        let view = self.html.page_scroll.bounds();
        let css = self.html.css.get().max(0.001);
        [
            (f32::from(at.x - origin.x) / css).round() as i32,
            (f32::from(at.y - view.top() - self.html.page_scroll.offset().y) / css).round() as i32,
        ]
    }

    /// The text selected, on the clipboard; whether there was any.
    fn html_copy(&mut self, cx: &mut Context<Self>) -> bool {
        let text = self.html_selected_text();
        text.is_some_and(|text| {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            true
        })
    }

    /// The text the shown selection covers.
    pub fn html_selected_text(&self) -> Option<String> {
        let current = self.html.page.current.as_ref()?;
        (current.paint.selection.is_some() && current.paint.selection == self.html.selection)
            .then(|| current.text.clone())
            .flatten()
    }

    /// The document's links, each with its `href` and boxes.
    #[cfg(any(test, feature = "test-support"))]
    pub fn html_link_urls(&self) -> Vec<String> {
        self.html
            .page
            .current
            .iter()
            .flat_map(|c| c.links.iter().map(|l| l.url.clone()))
            .collect()
    }

    /// A link of the page: its web or mail URL in the default handler (the
    /// PDF viewer's `safe_link` and opener).
    fn open_html_link(&mut self, index: usize, window: &Window, cx: &mut Context<Self>) {
        // A `#fragment` link scrolls the page to its target's top.
        let link = self
            .html
            .page
            .current
            .as_ref()
            .and_then(|c| c.links.get(index));
        if link.is_some_and(|l| l.url.starts_with('#')) {
            if let Some(y) = link.and_then(|l| l.target) {
                let css = self.html.css.get();
                self.scroll_html_page(y * css, cx);
            }
            return;
        }
        let Some(url) = self
            .html
            .page
            .current
            .as_ref()
            .and_then(|c| c.links.get(index))
            .and_then(|l| crate::domain::pdf_view::safe_link(&l.url))
        else {
            return;
        };
        let open = (AppState::get(cx).pdf_links)(url);
        let client = window.window_handle().window_id().as_u64();
        self.html.link_task = Some(cx.spawn(async move |this, cx| {
            let opened = open.await;
            this.update(cx, |this, cx| {
                this.html.link_task = None;
                if let Err(message) = opened {
                    crate::ui::mutations::toast(
                        client,
                        crate::domain::toast::ToastKind::Error,
                        format!("Cannot open link: {message}"),
                        cx,
                    );
                }
            })
            .ok();
        }));
    }

    /// The held tiles as pictures on the sheet, the stale paint's under
    /// the current's; `to_logical` is logical pixels a CSS pixel.
    fn html_tiles(&self, to_logical: f32) -> Vec<AnyElement> {
        let page = &self.html.page;
        page.stale
            .iter()
            .chain(page.current.iter())
            .flat_map(|painted| {
                // Device pixels of this paint to logical pixels.
                let k = to_logical / painted.paint.scale;
                painted.tiles.iter().map(move |(tile, image)| {
                    let size = image.size(0);
                    img(ImageSource::Render(image.clone()))
                        .absolute()
                        .left(px((tile.col * TILE) as f32 * k))
                        .top(px((tile.row * TILE) as f32 * k))
                        .w(px(size.width.0 as f32 * k))
                        .h(px(size.height.0 as f32 * k))
                        .into_any_element()
                })
            })
            .collect()
    }

    /// The layer of the page's fixed boxes and the links in them, over the
    /// viewport at its own top left (the sheet scrolls under it). The last
    /// paint's layer stays until the current one has answered.
    fn html_pinned(&self, to_logical: f32, cx: &mut Context<Self>) -> AnyElement {
        let page = &self.html.page;
        let shown = page
            .current
            .as_ref()
            .filter(|c| c.height.is_some())
            .or(page.stale.as_ref());
        let layer = shown.and_then(|p| {
            let image = p.pinned.clone()?;
            let size = image.size(0);
            let k = to_logical / p.paint.scale;
            Some(
                img(ImageSource::Render(image))
                    .id("html-pinned")
                    .test_support()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(px(size.width.0 as f32 * k))
                    .h(px(size.height.0 as f32 * k)),
            )
        });
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .children(layer)
            .children(self.html_links(to_logical, true, cx))
            .into_any_element()
    }

    /// The document's links as hit areas over the sheet, one box a line a
    /// link wraps over (`<a href>`; LB:html-preview-r3). Each opens as the
    /// PDF viewer's do: an http, https or mailto URL in the default
    /// handler, nothing else.
    fn html_links(&self, to_logical: f32, pinned: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(current) = self.html.page.current.as_ref() else {
            return Vec::new();
        };
        let accent = Tokens::get(cx).c(|t| t.accent);
        let mut out = Vec::new();
        for (i, link) in current.links.iter().enumerate() {
            if link.pinned != pinned {
                continue;
            }
            for (j, [x, y, w, h]) in link.boxes.iter().enumerate() {
                let id = i * crate::model::html_raster::MAX_LINK_BOXES + j;
                out.push(
                    div()
                        .id((
                            if pinned {
                                "html-pinned-link"
                            } else {
                                "html-link"
                            },
                            id,
                        ))
                        .test_support()
                        .aria_label(link.url.clone())
                        .absolute()
                        .left(px(x * to_logical))
                        .top(px(y * to_logical))
                        .w(px(w * to_logical))
                        .h(px(h * to_logical))
                        .cursor_pointer()
                        .hover(move |s| s.border_b_1().border_color(accent))
                        .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                            if crate::ui::pointer_click(e) {
                                this.open_html_link(i, window, cx);
                            }
                        }))
                        .into_any_element(),
                );
            }
        }
        out
    }

    /// `.html-controls`: zoom out, the magnification, zoom in, Fit and 100%,
    /// then fullscreen, centred in a bar over the page.
    fn html_controls(
        &self,
        zoom: Zoom,
        pane: f32,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let out = html_zoom::step(zoom, pane, -1);
        let into = html_zoom::step(zoom, pane, 1);
        let button = |control: HtmlControl, cx: &mut Context<Self>| {
            let i = CONTROLS.iter().position(|c| *c == control).unwrap_or(0);
            let handle = self.html.controls.get(i).cloned();
            let focused = handle.as_ref().is_some_and(|h| h.is_focused(window));
            let (id, label, glyph, enabled, pressed): (&str, &str, &str, bool, bool) = match control
            {
                HtmlControl::ZoomOut => (
                    "html-zoom-out",
                    "Zoom HTML out",
                    "\u{2212}",
                    out.is_some(),
                    false,
                ),
                HtmlControl::ZoomIn => ("html-zoom-in", "Zoom HTML in", "+", into.is_some(), false),
                HtmlControl::Fit => ("html-fit", "Fit", "Fit", true, zoom == Zoom::Fit),
                HtmlControl::Actual => (
                    "html-actual",
                    "100%",
                    "100%",
                    true,
                    zoom == Zoom::Scale(1.0),
                ),
                HtmlControl::Fullscreen if self.fullscreen => (
                    "html-fullscreen",
                    "Exit HTML fullscreen",
                    "\u{26f6}",
                    true,
                    false,
                ),
                HtmlControl::Fullscreen => (
                    "html-fullscreen",
                    "View HTML fullscreen",
                    "\u{26f6}",
                    true,
                    false,
                ),
            };
            let text = matches!(control, HtmlControl::Fit | HtmlControl::Actual);
            // `.html-controls button`: 28px tall, at least 28px wide, 0 6px.
            div()
                .id(id)
                .test_support()
                .aria_label(label)
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .min_w(tk.px(28.))
                .h(tk.px(28.))
                .px(tk.px(6.))
                .rounded(tk.px(4.))
                // A <button>: letter-spacing: normal (UA stylesheet).
                .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
                .text_color(tk.c(|t| t.text_secondary))
                .when(text, |d| d.text_size(tk.text_px(11.)))
                .when(pressed, |d| {
                    d.text_color(tk.c(|t| t.text_primary)).bg(tk.c(|t| t.hover))
                })
                .when(!enabled, |d| d.opacity(0.4))
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(tk.c(|t| t.hover)).text_color(tk.c(|t| t.text_primary)))
                })
                .when_some(handle, |d, h| d.track_focus(&h))
                // `:focus-visible`: the focus stroke over the button.
                .relative()
                .when(focused, |d| {
                    d.child(ring(tk.px(2.), tk.px(4.), tk.c(|t| t.focus_stroke)))
                })
                .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                    if crate::ui::pointer_click(e) {
                        cx.stop_propagation();
                        this.press_html(control, window, cx);
                    }
                }))
                .child(glyph.test_text(glyph.to_string()))
        };
        let label = html_zoom::label(zoom, pane);
        div()
            .id("html-controls")
            .test_support()
            .aria_label("HTML viewing controls")
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(tk.px(8.))
            .px(tk.px(8.))
            .py(tk.px(6.))
            .border_b_1()
            .border_color(tk.c(|t| t.divider))
            .bg(tk.c(|t| t.card_secondary))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(tk.px(2.))
                    .child(button(HtmlControl::ZoomOut, cx))
                    .child(
                        // `.html-zoom`: tabular 11px, at least 38px.
                        div()
                            .id("html-zoom")
                            .test_support()
                            .aria_label("HTML magnification")
                            .min_w(tk.px(38.))
                            .text_size(tk.text_px(11.))
                            .text_color(tk.c(|t| t.text_secondary))
                            .flex()
                            .justify_center()
                            .child(label.clone().test_text(label)),
                    )
                    .child(button(HtmlControl::ZoomIn, cx))
                    .child(button(HtmlControl::Fit, cx))
                    .child(button(HtmlControl::Actual, cx)),
            )
            .child(button(HtmlControl::Fullscreen, cx))
            .on_key_down(cx.listener(Self::html_controls_key))
            .on_key_up(cx.listener(Self::html_controls_key_up))
            .into_any_element()
    }

    /// A focused bar button takes Enter and Space as a `<button>` does
    /// (`domain::button_keys`); nothing else sees them.
    fn html_controls_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.html.controls.iter().position(|h| h.is_focused(window)) else {
            return;
        };
        let k = &e.keystroke;
        let modified = k.modifiers.modified();
        let (keys, outcome) =
            std::mem::take(&mut self.html.keys).key_down(i, &k.key, modified, e.is_held);
        self.html.keys = keys;
        self.html_control_outcome(i, outcome, window, cx);
    }

    fn html_controls_key_up(
        &mut self,
        e: &KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.html.controls.iter().position(|h| h.is_focused(window)) else {
            return;
        };
        let (keys, outcome) = std::mem::take(&mut self.html.keys).key_up(i, &e.keystroke.key);
        self.html.keys = keys;
        self.html_control_outcome(i, outcome, window, cx);
    }

    fn html_control_outcome(
        &mut self,
        i: usize,
        outcome: KeyOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            KeyOutcome::Press => {
                cx.stop_propagation();
                self.press_html(CONTROLS[i], window, cx);
            }
            KeyOutcome::Consume => cx.stop_propagation(),
            KeyOutcome::Pass => {}
        }
    }

    fn press_html(&mut self, control: HtmlControl, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.html.pane.get();
        let zoom = self.html.zoom;
        match control {
            HtmlControl::ZoomOut => {
                if let Some(next) = html_zoom::step(zoom, pane, -1) {
                    self.zoom_html(Zoom::Scale(next), cx);
                }
            }
            HtmlControl::ZoomIn => {
                if let Some(next) = html_zoom::step(zoom, pane, 1) {
                    self.zoom_html(Zoom::Scale(next), cx);
                }
            }
            HtmlControl::Fit => self.zoom_html(Zoom::Fit, cx),
            HtmlControl::Actual => self.zoom_html(Zoom::Scale(1.0), cx),
            HtmlControl::Fullscreen => {
                let on = !self.fullscreen;
                self.set_fullscreen(on, window, cx);
            }
        }
    }

    /// Zooms to `next` about the visible centre, across and down.
    pub fn zoom_html(&mut self, next: Zoom, cx: &mut Context<Self>) {
        let unit = crate::ui::theme::Tokens::get(cx).scale;
        let pane = self.html.pane.get();
        let (from, to) = (self.html.zoom, next);
        let before = html_zoom::frame(from, pane).painted_width.floor();
        let after = html_zoom::frame(to, pane).painted_width.floor();
        let offset = self.html.scroll.offset();
        let left = html_zoom::recentre(-f32::from(offset.x) / unit, pane, before, after);
        // Down the page: the text scales with the zoom, so the visible
        // centre is kept as a fraction of the page's height, applied once
        // the page is laid out at the new scale (its spacing does not all
        // scale, so the height is measured, not predicted).
        let page = &self.html.page_scroll;
        let viewport = f32::from(page.bounds().size.height);
        let tall = f32::from(page.max_offset().y) + viewport;
        if tall > 0.0 && from != to {
            let centre = -f32::from(page.offset().y) + viewport / 2.0;
            self.html.anchor.set(Some(centre / tall));
            // Meanwhile, the scales' ratio: close, so the first frame at
            // the new scale barely moves.
            let ratio = html_zoom::scale(to, pane) / html_zoom::scale(from, pane);
            let top =
                html_zoom::recentre(-f32::from(page.offset().y), viewport, tall, tall * ratio);
            page.set_offset(point(page.offset().x, px(-top)));
        }
        self.html.zoom = next;
        self.html
            .scroll
            .set_offset(point(px(-left * unit), offset.y));
        cx.notify();
    }
}

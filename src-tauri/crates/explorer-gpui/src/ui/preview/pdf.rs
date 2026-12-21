//! The PDF viewer (`PdfPreview.svelte`): one page at a time, drawn at the
//! size the viewport shows it, under a toolbar of page and zoom controls.
//!
//! The shell never parses the document. Its bytes are read through the
//! platform (`model::pdf`, bounded) and handed to the out-of-process helper
//! (`model::pdf_raster`) through the preview's worker (`AppState::svg`):
//! once for the page sizes, then per page at the scale it is shown. A page
//! job dropped (another page, another scale, the viewer gone) kills its
//! child. Geometry and input rules are `domain::pdf_view`.
//!
//! Lengths are viewport units: design pixels docked, unscaled pixels
//! fullscreen (the fullscreen pane cancels the app zoom). The viewport is
//! measured in the frame that lays it out (`fit.rs`), and the page placed
//! from that measurement, so a resize never draws a frame at the old size.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::button_keys::{ButtonKeys, KeyOutcome};
use crate::domain::pdf_view::{
    self as dv, Click, Density, PdfKey, PdfView, Pointer, Wheel, FIT, MAX_ZOOM, ZOOM_STEP,
};
use crate::domain::toast::ToastKind;
use crate::model::pdf_raster::{
    checked_links, InfoJob, Link, LinkTarget, PageJob, PageSize, MAX_SCALE,
};
use crate::ui::app_state::AppState;
use crate::ui::preview::fit;
use crate::ui::theme::Tokens;

/// A drawn page is drawn again once the scale it is shown at differs by
/// more than this from the scale it was drawn at.
const REDRAW_TOLERANCE: f32 = 0.02;

/// What the viewer asks of the preview around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfEvent {
    ToggleFullscreen,
    /// Docked Left/Right at fit: the previous/next file.
    StepSibling(i32),
}

/// A toolbar button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Previous,
    Next,
    ZoomOut,
    ZoomIn,
    Fit,
    Fullscreen,
}

const CONTROLS: [Control; 6] = [
    Control::Previous,
    Control::Next,
    Control::ZoomOut,
    Control::ZoomIn,
    Control::Fit,
    Control::Fullscreen,
];

enum Document {
    Loading,
    Failed(String),
    Ready {
        bytes: Arc<Vec<u8>>,
        pages: Vec<PageSize>,
    },
}

/// The page on screen.
struct Drawn {
    /// 0-based.
    index: u32,
    /// Device pixels per PDF unit it was drawn at.
    scale: f32,
    image: Arc<RenderImage>,
    links: Vec<Link>,
}

/// What the viewport measured in its last frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Measured {
    /// In viewport units.
    viewport: dv::Size,
    /// Its top left, window pixels.
    origin: Point<Pixels>,
    /// Window pixels per viewport unit.
    unit: f32,
    /// Device pixels per window pixel.
    device: f32,
}

pub struct PdfViewer {
    /// Window pixels per CSS pixel of its chrome: the app zoom docked, 1
    /// fullscreen (the preview sets it before each frame).
    pub unit: f32,
    path: String,
    name: String,
    fullscreen: bool,
    document: Document,
    /// 1-based.
    page: u32,
    /// The page or a link failed (`Cannot preview PDF: …`); the page hides.
    error: Option<String>,
    view: PdfView,
    /// The viewport `view` holds for (units).
    viewport: dv::Size,
    measured: Rc<Cell<Measured>>,
    drawn: Option<Drawn>,
    /// The page and scale being drawn.
    drawing: Option<(u32, f32)>,
    load_task: Option<Task<()>>,
    draw_task: Option<Task<()>>,
    link_task: Option<Task<()>>,
    /// Pages no longer shown, to drop from the atlas at the next frame.
    retired: Vec<Arc<RenderImage>>,
    pointer: Pointer,
    focus: FocusHandle,
    controls: Vec<FocusHandle>,
    /// The toolbar buttons' Enter and Space, by [`CONTROLS`] index.
    control_keys: ButtonKeys<usize>,
    links: Vec<FocusHandle>,
}

impl EventEmitter<PdfEvent> for PdfViewer {}

impl PdfViewer {
    /// A viewer for the PDF at wire `path`, reading it at once.
    pub fn new(path: String, name: String, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            unit: 1.0,
            path,
            name,
            fullscreen: false,
            document: Document::Loading,
            page: 1,
            error: None,
            view: FIT,
            viewport: dv::Size::default(),
            measured: Rc::default(),
            drawn: None,
            drawing: None,
            load_task: None,
            draw_task: None,
            link_task: None,
            retired: Vec::new(),
            pointer: Pointer::default(),
            focus: cx.focus_handle().tab_stop(true),
            controls: CONTROLS
                .iter()
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            control_keys: ButtonKeys::default(),
            links: Vec::new(),
        };
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let state = AppState::get(cx);
        let read = (state.pdf_reader)(self.path.clone());
        let svg = state.svg.clone();
        let path = self.path.clone();
        self.load_task = Some(cx.spawn(async move |this, cx| {
            let document = match read.await {
                Err(message) => Document::Failed(message),
                Ok(bytes) => {
                    let bytes = Arc::new(bytes);
                    match svg.run(Some(path), InfoJob(bytes.clone())).await {
                        Ok(Ok(info)) => Document::Ready {
                            bytes,
                            pages: info.pages,
                        },
                        Ok(Err(message)) => Document::Failed(message),
                        Err(_) => Document::Failed("The PDF could not be read.".into()),
                    }
                }
            };
            this.update(cx, |this, cx| {
                this.document = document;
                this.load_task = None;
                this.sync(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    // ── What it shows (also what tests read) ─────────────────────────────

    #[cfg(any(test, feature = "test-support"))]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The page number shown, 1-based.
    #[cfg(any(test, feature = "test-support"))]
    pub fn page_number(&self) -> u32 {
        self.page
    }

    /// 0 until the document is read.
    pub fn page_count(&self) -> u32 {
        match &self.document {
            Document::Ready { pages, .. } => pages.len() as u32,
            _ => 0,
        }
    }

    /// The page toolbar's `n / N` (`…` while the count is unknown).
    pub fn page_label(&self) -> String {
        match self.page_count() {
            0 => format!("{} / …", self.page),
            n => format!("{} / {n}", self.page),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn zoom_label(&self) -> String {
        dv::zoom_label(self.view.zoom)
    }

    /// The current page is drawn and nothing failed (`.pdf-page.ready`).
    pub fn is_ready(&self) -> bool {
        self.error.is_none()
            && matches!(self.document, Document::Ready { .. })
            && self
                .drawn
                .as_ref()
                .is_some_and(|d| d.index + 1 == self.page)
    }

    /// Nothing is being read or drawn.
    #[cfg(any(test, feature = "test-support"))]
    pub fn is_idle(&self) -> bool {
        self.load_task.is_none() && self.draw_task.is_none() && self.link_task.is_none()
    }

    /// `Cannot preview PDF: …` when the document, a page or a link failed.
    pub fn message(&self) -> Option<String> {
        let failed = match &self.document {
            Document::Failed(message) => Some(message.as_str()),
            _ => self.error.as_deref(),
        };
        match failed {
            Some(message) => Some(format!("Cannot preview PDF: {message}")),
            None if !self.is_ready() => Some("Loading PDF…".into()),
            None => None,
        }
    }

    /// The colour at the centre of the page drawn, as RGBA (`centerColor`).
    #[cfg(any(test, feature = "test-support"))]
    pub fn page_center_color(&self) -> Option<[u8; 4]> {
        let drawn = self.drawn.as_ref().filter(|_| self.is_ready())?;
        let size = drawn.image.size(0);
        let (w, h) = (size.width.0 as usize, size.height.0 as usize);
        let bytes = drawn.image.as_bytes(0)?;
        let at = ((h / 2) * w + w / 2) * 4;
        let px = bytes.get(at..at + 4)?;
        Some([px[2], px[1], px[0], px[3]])
    }

    /// The drawn page's size in device pixels.
    #[cfg(any(test, feature = "test-support"))]
    pub fn drawn_pixels(&self) -> Option<(u32, u32)> {
        let size = self.drawn.as_ref()?.image.size(0);
        Some((size.width.0 as u32, size.height.0 as u32))
    }

    pub fn set_fullscreen(&mut self, on: bool) {
        if self.fullscreen != on {
            self.fullscreen = on;
            self.pointer.cancel();
        }
    }

    /// Gives the keyboard to the viewport (`.pdf-viewport`, `tabindex=0`).
    #[cfg(any(test, feature = "test-support"))]
    pub fn focus_viewport(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    /// Gives the keyboard to a toolbar button (its Tab stop).
    #[cfg(any(test, feature = "test-support"))]
    pub fn focus_control(&self, control: Control, window: &mut Window, cx: &mut App) {
        if let Some(i) = CONTROLS.iter().position(|c| *c == control) {
            self.controls[i].focus(window, cx);
        }
    }

    /// The drawn page's link to `url`, by position.
    #[cfg(any(test, feature = "test-support"))]
    pub fn link_index(&self, url: &str) -> Option<usize> {
        self.drawn
            .as_ref()?
            .links
            .iter()
            .position(|l| matches!(&l.target, LinkTarget::Url(u) if u == url))
    }

    /// Gives the keyboard to the drawn page's `index`th link.
    #[cfg(any(test, feature = "test-support"))]
    pub fn focus_link(&self, index: usize, window: &mut Window, cx: &mut App) {
        if let Some(handle) = self.links.get(index) {
            handle.focus(window, cx);
        }
    }

    /// A toolbar button or a link holds the keyboard: its keys are its own
    /// (`closest("button, a, …")`, #1010).
    pub fn control_focused(&self, window: &Window) -> bool {
        self.controls
            .iter()
            .chain(&self.links)
            .any(|h| h.is_focused(window))
    }

    fn page_size(&self) -> Option<dv::Size> {
        match &self.document {
            Document::Ready { pages, .. } => pages
                .get(self.page as usize - 1)
                .map(|p| dv::Size::new(p.width, p.height)),
            _ => None,
        }
    }

    // ── Changes ──────────────────────────────────────────────────────────

    /// Catches the view up with the last measured viewport, then draws the
    /// page at the scale it is shown, unless it already is.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let measured = self.measured.get();
        if measured.viewport != self.viewport {
            if let Some(page) = self.page_size() {
                self.view = if self.viewport.width > 0.0 {
                    dv::resize(self.view, page, self.viewport, measured.viewport)
                } else {
                    FIT
                };
            }
            self.viewport = measured.viewport;
            self.pointer.cancel();
            cx.notify();
        }
        self.draw(cx);
    }

    fn draw(&mut self, cx: &mut Context<Self>) {
        let (Some(page), Document::Ready { bytes, .. }) = (self.page_size(), &self.document) else {
            return;
        };
        if self.error.is_some() {
            return;
        }
        let measured = self.measured.get();
        let scale =
            dv::fit_scale(page, self.viewport) * self.view.zoom * measured.unit * measured.device;
        if !(scale.is_finite() && scale > 0.0) {
            return;
        }
        // The helper draws at most `MAX_SCALE` device pixels a unit (and
        // `PAGE_SIDES[0]` a side): a small page zoomed past that is drawn at
        // the cap and shown magnified. `scale` stays what was asked, so the
        // page is not asked for again while the view holds.
        let drawn_at = scale.min(MAX_SCALE);
        let index = self.page - 1;
        let close = |(i, s): (u32, f32)| i == index && (s / scale - 1.0).abs() <= REDRAW_TOLERANCE;
        if self.drawing.is_some_and(close)
            || self
                .drawn
                .as_ref()
                .is_some_and(|d| close((d.index, d.scale)))
        {
            return;
        }
        let job = AppState::get(cx).svg.run(
            Some(self.path.clone()),
            PageJob {
                bytes: bytes.clone(),
                index,
                scale: drawn_at,
            },
        );
        let pages = self.page_count();
        self.drawing = Some((index, scale));
        // Replacing the task drops the previous job, killing its child.
        self.draw_task = Some(cx.spawn(async move |this, cx| {
            let drawn = job.await;
            this.update(cx, |this, cx| {
                this.draw_task = None;
                this.drawing = None;
                if this.page != index + 1 {
                    return;
                }
                match drawn {
                    Ok(Ok(page)) => {
                        let image = Arc::new(RenderImage::new(vec![page.frame]));
                        this.retire();
                        this.links = page.links.iter().map(|_| cx.focus_handle()).collect();
                        this.drawn = Some(Drawn {
                            index,
                            // As asked: a page drawn smaller at the side cap
                            // is not asked for again at the same scale.
                            scale,
                            image,
                            links: checked_links(page.links, pages),
                        });
                    }
                    Ok(Err(message)) => this.error = Some(message),
                    Err(_) => this.error = Some("The PDF page could not be drawn.".into()),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn retire(&mut self) {
        if let Some(drawn) = self.drawn.take() {
            self.retired.push(drawn.image);
        }
        self.links.clear();
    }

    /// Shows page `number` (clamped), at fit (`selectPage`).
    fn select_page(&mut self, number: i64, cx: &mut Context<Self>) {
        let count = self.page_count();
        if count == 0 {
            return;
        }
        let number = number.clamp(1, count as i64) as u32;
        if number == self.page && self.drawn.is_some() && self.error.is_none() {
            return;
        }
        self.page = number;
        self.view = FIT;
        self.error = None;
        self.pointer.cancel();
        self.retire();
        self.drawing = None;
        self.draw_task = None;
        self.draw(cx);
        cx.notify();
    }

    /// The anchor of a zoom started from the toolbar or keyboard: the
    /// viewport's centre (#728).
    fn zoom_to(&mut self, next: f32, anchor: dv::Point, cx: &mut Context<Self>) {
        let Some(page) = self.page_size() else {
            return;
        };
        self.view = dv::zoom(self.view, next, anchor, page, self.viewport);
        self.redraw(cx);
    }

    fn fit(&mut self, cx: &mut Context<Self>) {
        self.view = FIT;
        self.pointer.cancel();
        self.redraw(cx);
    }

    /// The view changed on request (a zoom, Fit): a page or link error is
    /// cleared and the page drawn afresh, so a later good request recovers.
    fn redraw(&mut self, cx: &mut Context<Self>) {
        if self.error.take().is_some() {
            self.drawing = None;
            self.draw_task = None;
        }
        self.draw(cx);
        cx.notify();
    }

    fn pan(&mut self, delta: dv::Point, cx: &mut Context<Self>) {
        if let Some(page) = self.page_size() {
            self.view = dv::pan(self.view, delta, page, self.viewport);
            cx.notify();
        }
    }

    fn activate(&mut self, control: Control, cx: &mut Context<Self>) {
        let has_page = self.page_size().is_some();
        match control {
            Control::Previous if self.page > 1 => self.select_page(self.page as i64 - 1, cx),
            Control::Next if self.page < self.page_count() => {
                self.select_page(self.page as i64 + 1, cx)
            }
            Control::ZoomOut if has_page && self.view.zoom > 1.0 => {
                self.zoom_to(self.view.zoom - ZOOM_STEP, dv::Point::default(), cx)
            }
            Control::ZoomIn if has_page && self.view.zoom < MAX_ZOOM => {
                self.zoom_to(self.view.zoom + ZOOM_STEP, dv::Point::default(), cx)
            }
            Control::Fit if has_page => self.fit(cx),
            Control::Fullscreen if has_page => cx.emit(PdfEvent::ToggleFullscreen),
            _ => {}
        }
    }

    /// A link of the drawn page: its page, or its web or mail URL in the
    /// default handler (`activateLink`).
    fn open_link(&mut self, index: usize, window: &Window, cx: &mut Context<Self>) {
        let Some(link) = self.drawn.as_ref().and_then(|d| d.links.get(index)) else {
            return;
        };
        match &link.target {
            LinkTarget::Page(page) => self.select_page(*page as i64 + 1, cx),
            LinkTarget::Unresolved => {
                self.error = Some("Invalid PDF link destination.".into());
                cx.notify();
            }
            LinkTarget::Url(url) => {
                let Some(url) = dv::safe_link(url) else {
                    return;
                };
                let open = (AppState::get(cx).pdf_links)(url);
                let client = window.window_handle().window_id().as_u64();
                self.link_task = Some(cx.spawn(async move |this, cx| {
                    let opened = open.await;
                    this.update(cx, |this, cx| {
                        this.link_task = None;
                        if let Err(message) = opened {
                            crate::ui::mutations::toast(
                                client,
                                ToastKind::Error,
                                format!("Cannot open PDF link: {message}"),
                                cx,
                            );
                        }
                    })
                    .ok();
                }));
            }
        }
    }

    /// A key for the viewer; whether it took it. `on_viewport`: the
    /// viewport itself holds the keyboard (only there does Enter toggle
    /// fullscreen). Keys with Ctrl, Alt or the platform key are never its.
    pub fn key(
        &mut self,
        keystroke: &Keystroke,
        on_viewport: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = &keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return false;
        }
        let Some(key) = dv::key(
            &keystroke.key,
            keystroke.key_char.as_deref(),
            self.fullscreen,
            self.view.is_zoomed() && self.page_size().is_some(),
        ) else {
            return false;
        };
        match key {
            PdfKey::ZoomIn => self.zoom_to(self.view.zoom + ZOOM_STEP, dv::Point::default(), cx),
            PdfKey::ZoomOut => self.zoom_to(self.view.zoom - ZOOM_STEP, dv::Point::default(), cx),
            PdfKey::Fit => self.fit(cx),
            PdfKey::Page(delta) => self.select_page(self.page as i64 + delta as i64, cx),
            PdfKey::First => self.select_page(1, cx),
            PdfKey::Last => self.select_page(self.page_count() as i64, cx),
            PdfKey::ToggleFullscreen if on_viewport => cx.emit(PdfEvent::ToggleFullscreen),
            PdfKey::ToggleFullscreen => return false,
            PdfKey::Pan(delta) => self.pan(delta, cx),
            PdfKey::Sibling(delta) => cx.emit(PdfEvent::StepSibling(delta)),
        }
        true
    }

    // ── Pointer ──────────────────────────────────────────────────────────

    /// `at` (window) in viewport units from its top left.
    fn local(&self, at: Point<Pixels>) -> dv::Point {
        let m = self.measured.get();
        let unit = m.unit.max(0.01);
        dv::Point::new(
            f32::from(at.x - m.origin.x) / unit,
            f32::from(at.y - m.origin.y) / unit,
        )
    }

    fn link_under(&self, at: dv::Point) -> Option<usize> {
        let drawn = self.drawn.as_ref().filter(|_| self.is_ready())?;
        dv::link_at(
            drawn.links.iter().map(|l| l.rect),
            self.view,
            self.page_size()?,
            self.viewport,
            at,
        )
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.sync(cx);
        if !self.is_ready() {
            return;
        }
        self.focus.focus(window, cx);
        let at = self.local(e.position);
        let link = self.link_under(at);
        if self.pointer.press(at, link, self.view.is_zoomed()) {
            cx.notify();
        }
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.pointer.is_panning() {
            return;
        }
        if e.pressed_button != Some(MouseButton::Left) {
            // The button came up where the viewport never saw it: the
            // gesture is lost (`pointercancel`, `lostpointercapture`).
            self.pointer.cancel();
            cx.notify();
            return;
        }
        if let Some(delta) = self.pointer.moved(self.local(e.position)) {
            self.pan(delta, cx);
        }
    }

    fn mouse_up(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        if let Some(delta) = self.pointer.release(self.local(e.position)) {
            self.pan(delta, cx);
            cx.notify();
        }
    }

    fn click(&mut self, e: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let at = self.local(e.position());
        // GPUI reports the click before the release's own listener: the
        // release ends the gesture first, so a drag's click is known.
        if let Some(delta) = self.pointer.release(at) {
            self.pan(delta, cx);
        }
        let link = self.link_under(at);
        let ready = self.is_ready();
        let click = self.pointer.click(link, ready, self.view.zoom == 1.0);
        if e.click_count() > 1 {
            return;
        }
        match click {
            Click::Link(index) => self.open_link(index, window, cx),
            Click::ToggleFullscreen => cx.emit(PdfEvent::ToggleFullscreen),
            Click::Nothing => {}
        }
    }

    fn scroll(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let Some(page) = self.page_size() else {
            return;
        };
        cx.stop_propagation();
        self.sync(cx);
        let unit = self.measured.get().unit.max(0.01);
        // A line is 16 CSS pixels (`deltaMode === 1`).
        let delta = e.delta.pixel_delta(px(16. * unit));
        let delta = dv::Point::new(f32::from(delta.x) / unit, f32::from(delta.y) / unit);
        let ctrl = e.modifiers.control || e.modifiers.platform;
        match dv::wheel(delta, ctrl, self.view.is_zoomed()) {
            Wheel::Zoom { factor } => {
                let at = self.local(e.position);
                let anchor = dv::Point::new(
                    at.x - self.viewport.width / 2.0,
                    at.y - self.viewport.height / 2.0,
                );
                self.view = dv::zoom(
                    self.view,
                    self.view.zoom * factor,
                    anchor,
                    page,
                    self.viewport,
                );
                self.redraw(cx);
            }
            Wheel::Pan(delta) => self.pan(delta, cx),
            Wheel::Page(step) => self.select_page(self.page as i64 + step as i64, cx),
            Wheel::Nothing => {}
        }
    }

    fn viewport_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.links.iter().position(|h| h.is_focused(window)) {
            // A focused link: Enter opens it; nothing else is the viewer's.
            if e.keystroke.key == "enter" {
                cx.stop_propagation();
                self.open_link(index, window, cx);
            }
            return;
        }
        if self.focus.is_focused(window) && self.key(&e.keystroke, true, cx) {
            cx.stop_propagation();
        }
    }

    fn root_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A focused toolbar button takes Enter and Space as a `<button>`
        // does (`domain::button_keys`).
        if let Some(i) = self.controls.iter().position(|h| h.is_focused(window)) {
            let (keys, outcome) = std::mem::take(&mut self.control_keys).key_down(
                i,
                &e.keystroke.key,
                e.keystroke.modifiers.modified(),
                e.is_held,
            );
            self.control_keys = keys;
            self.control_outcome(i, outcome, cx);
        }
    }

    fn root_key_up(&mut self, e: &KeyUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.controls.iter().position(|h| h.is_focused(window)) {
            let (keys, outcome) =
                std::mem::take(&mut self.control_keys).key_up(i, &e.keystroke.key);
            self.control_keys = keys;
            self.control_outcome(i, outcome, cx);
        }
    }

    fn control_outcome(&mut self, i: usize, outcome: KeyOutcome, cx: &mut Context<Self>) {
        match outcome {
            KeyOutcome::Press => {
                cx.stop_propagation();
                self.activate(CONTROLS[i], cx);
            }
            KeyOutcome::Consume => cx.stop_propagation(),
            KeyOutcome::Pass => {}
        }
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    fn control(
        &self,
        control: Control,
        enabled: bool,
        unit: f32,
        density: Density,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tk = Tokens::get(cx);
        let u = move |v: f32| px(v * unit);
        let (id, label, glyph): (&'static str, &'static str, &'static str) = match control {
            Control::Previous => ("pdf-previous", "Previous PDF page", "\u{2039}"),
            Control::Next => ("pdf-next", "Next PDF page", "\u{203a}"),
            Control::ZoomOut => ("pdf-zoom-out", "Zoom PDF out", "\u{2212}"),
            Control::ZoomIn => ("pdf-zoom-in", "Zoom PDF in", "+"),
            Control::Fit => ("pdf-fit", "Fit", "Fit"),
            Control::Fullscreen if self.fullscreen => {
                ("pdf-fullscreen", "Exit PDF fullscreen", "\u{26f6}")
            }
            Control::Fullscreen => ("pdf-fullscreen", "View PDF fullscreen", "\u{26f6}"),
        };
        let i = CONTROLS.iter().position(|c| *c == control).unwrap_or(0);
        let focused = self.controls[i].is_focused(window);
        // `.pdf-controls button` (min-width 28px, 0 6px), tighter compact.
        let (pad, min) = if density == Density::Regular {
            (6., 28.)
        } else {
            (4., 24.)
        };
        div()
            .id(id)
            .test_support()
            .aria_label(label)
            .track_focus(&self.controls[i])
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .min_w(u(min))
            .h(u(28.))
            .px(u(pad))
            .rounded(u(4.))
            // A <button>: letter-spacing: normal (UA stylesheet).
            .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
            .text_color(tk.c(|t| t.text_secondary))
            .when(control == Control::Fit, |d| d.text_size(u(11.)))
            .when(!enabled, |d| d.opacity(0.4))
            .when(enabled, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(tk.c(|t| t.hover)).text_color(tk.c(|t| t.text_primary)))
            })
            // `:focus-visible`: the 2px focus stroke, inset, over the button.
            .relative()
            .when(focused, |d| {
                d.child(ring(u(2.), u(4.), tk.c(|t| t.focus_stroke)))
            })
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                if crate::ui::pointer_click(e) {
                    cx.stop_propagation();
                    this.activate(control, cx);
                }
            }))
            .child(glyph.test_text(glyph))
            .into_any_element()
    }

    fn readout(id: &'static str, text: String, unit: f32, tk: &Tokens) -> AnyElement {
        div()
            .id(id)
            .test_support()
            .when(id == "pdf-zoom", |d| d.aria_label("PDF magnification"))
            .flex_none()
            .min_w(px(38. * unit))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_center()
            .text_size(px(11. * unit))
            .text_color(tk.c(|t| t.text_secondary))
            .test_text(text.clone())
            .child(text)
            .into_any_element()
    }

    /// The viewer, with chrome at `unit` window pixels per CSS pixel (the
    /// app zoom docked, 1 fullscreen).
    pub fn render_with(
        &mut self,
        unit: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        for image in self.retired.drain(..) {
            cx.drop_image(image, Some(window));
        }
        let tk = Tokens::get(cx);
        let u = move |v: f32| px(v * unit);
        let density = dv::density(self.viewport.width);
        let has_page = self.page_size().is_some();
        let loading = matches!(self.document, Document::Loading);
        let zoom = self.view.zoom;
        let count = self.page_count();
        let compact = density != Density::Regular;
        let pages = div()
            .flex()
            .items_center()
            .min_w_0()
            .gap(u(if compact { 0. } else { 2. }))
            .child(self.control(
                Control::Previous,
                self.page > 1 && !loading,
                unit,
                density,
                window,
                cx,
            ))
            .child(Self::readout(
                "pdf-page-count",
                self.page_label(),
                unit,
                &tk,
            ))
            .child(self.control(
                Control::Next,
                self.page < count && !loading,
                unit,
                density,
                window,
                cx,
            ));
        // Minimal: page navigation and fullscreen only (#1583).
        let zooms = (density != Density::Minimal).then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(u(if compact { 0. } else { 2. }))
                .child(self.control(
                    Control::ZoomOut,
                    has_page && zoom > 1.0,
                    unit,
                    density,
                    window,
                    cx,
                ))
                .child(Self::readout("pdf-zoom", dv::zoom_label(zoom), unit, &tk))
                .child(self.control(
                    Control::ZoomIn,
                    has_page && zoom < MAX_ZOOM,
                    unit,
                    density,
                    window,
                    cx,
                ))
                .child(self.control(Control::Fit, has_page, unit, density, window, cx))
        });
        let controls = div()
            .id("pdf-controls")
            .test_support()
            .aria_label("PDF viewing controls")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(u(if compact { 4. } else { 8. }))
            .px(u(if compact { 6. } else { 8. }))
            .py(u(if compact { 4. } else { 6. }))
            .border_b_1()
            .border_color(tk.c(|t| t.divider))
            .bg(tk.c(|t| t.card_secondary))
            .text_size(u(13.))
            .child(pages)
            .children(zooms)
            .child(self.control(Control::Fullscreen, has_page, unit, density, window, cx))
            .on_key_down(cx.listener(Self::root_key))
            .on_key_up(cx.listener(Self::root_key_up));
        div()
            .id("pdf-preview")
            .test_support()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(controls)
            .child(self.render_viewport(unit, window, cx))
            .into_any_element()
    }

    fn render_viewport(
        &mut self,
        unit: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tk = Tokens::get(cx);
        let ready = self.is_ready();
        let message = self.message();
        let zoomed = self.view.is_zoomed();
        let panning = self.pointer.is_panning();
        let focused = self.focus.is_focused(window);
        let page = self.page_size();
        let (view, held) = (self.view, self.viewport);
        let measured = self.measured.clone();
        let weak = cx.entity().downgrade();
        let device = window.scale_factor();
        let drawn = self
            .drawn
            .as_ref()
            .filter(|_| ready)
            .map(|d| (d.image.clone(), d.links.clone()));
        let link_focus = self.links.clone();
        let focus_stroke = tk.c(|t| t.focus_stroke);
        let accent = tk.c(|t| t.accent);
        let label = format!("{}, PDF page {}", self.name, self.page);
        let surface = fit::fit_to_bounds(move |bounds, window, cx| {
            let viewport = dv::Size::new(
                f32::from(bounds.size.width) / unit,
                f32::from(bounds.size.height) / unit,
            );
            let now = Measured {
                viewport,
                origin: bounds.origin,
                unit,
                device,
            };
            if measured.get() != now {
                measured.set(now);
                // The view catches up (and the page is drawn at its new
                // size) after this frame, which already places it right.
                cx.defer(move |cx| {
                    weak.update(cx, |this, cx| this.sync(cx)).ok();
                });
            }
            let Some(page) = page else {
                return (bounds.origin, div().into_any_element());
            };
            // This frame's view: the one held, caught up with a resize.
            let view = if held == viewport || held.width <= 0.0 {
                if held.width <= 0.0 {
                    FIT
                } else {
                    view
                }
            } else {
                dv::resize(view, page, held, viewport)
            };
            let (origin, size) = dv::placement(view, page, viewport);
            let scale = if page.width > 0.0 {
                size.width / page.width
            } else {
                0.0
            };
            let at = bounds.origin + point(px(origin.x * unit), px(origin.y * unit));
            let sheet = div()
                .id("pdf-page")
                .test_support()
                .relative()
                .w(px(size.width * unit))
                .h(px(size.height * unit))
                // `.pdf-page`: white under the canvas, `0 1px 6px #0003`;
                // transparent until its page is drawn.
                .when_some(drawn, |d, (image, links)| {
                    d.bg(gpui_kit::white())
                        .shadow(vec![BoxShadow {
                            color: hsla(0., 0., 0., 0.2),
                            offset: point(px(0.), px(unit)),
                            blur_radius: px(6. * unit),
                            spread_radius: px(0.),
                            inset: false,
                        }])
                        .child(
                            img(ImageSource::Render(image))
                                .object_fit(ObjectFit::Fill)
                                .absolute()
                                .size_full(),
                        )
                        .children(links.into_iter().enumerate().map(|(i, link)| {
                            let [x, y, w, h] = link.rect;
                            let label = match &link.target {
                                LinkTarget::Url(url) => url.clone(),
                                LinkTarget::Page(n) => format!("Go to page {}", n + 1),
                                LinkTarget::Unresolved => "PDF link".into(),
                            };
                            let handle = link_focus.get(i).cloned();
                            let focused = handle.as_ref().is_some_and(|h| h.is_focused(window));
                            div()
                                .id(("pdf-link", i))
                                .test_support()
                                .aria_label(label)
                                .when_some(handle, |d, h| d.track_focus(&h))
                                .absolute()
                                .left(px(x * scale * unit))
                                .top(px(y * scale * unit))
                                .w(px(w * scale * unit))
                                .h(px(h * scale * unit))
                                .when(!zoomed, |d| d.cursor_pointer())
                                .hover(move |s| s.border_1().border_color(accent))
                                .when(focused, |d| d.child(ring(px(2.), px(0.), focus_stroke)))
                        }))
                });
            (at, sheet.into_any_element())
        })
        .absolute()
        .size_full();
        div()
            .id("pdf-viewport")
            .test_support()
            .aria_label(label)
            .track_focus(&self.focus)
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .when(zoomed && !panning, |d| d.cursor_grab())
            .when(panning, |d| d.cursor_grabbing())
            .on_key_down(cx.listener(Self::viewport_key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| this.mouse_move(e, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, e: &MouseUpEvent, _, cx| this.mouse_up(e, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, e: &MouseUpEvent, _, cx| this.mouse_up(e, cx)),
            )
            .on_click(cx.listener(Self::click))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| this.scroll(e, cx)))
            .child(surface)
            // `:focus-visible`: a 2px ring inset (`outline-offset: -2px`),
            // drawn over the viewport so it never changes the area the page
            // is laid out in.
            .when(focused, |d| {
                d.child(ring(px(2. * unit), px(0.), focus_stroke))
            })
            .when_some(message, |d, message| {
                d.child(
                    div()
                        .id("pdf-message")
                        .test_support()
                        .aria_label(message.clone())
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p(px(20. * unit))
                        .text_center()
                        .text_size(px(12. * unit))
                        .text_color(tk.c(|t| t.text_secondary))
                        .child(message),
                )
            })
            .into_any_element()
    }
}

/// A focus ring of `width` inside its parent's box, which is unchanged.
pub(super) fn ring(width: Pixels, radius: Pixels, color: Hsla) -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .rounded(radius)
        .border(width)
        .border_color(color)
}

impl Render for PdfViewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A toolbar button that lost focus drops its armed Space.
        let controls = &self.controls;
        self.control_keys =
            crate::ui::button_focus(std::mem::take(&mut self.control_keys), window, |&i| {
                controls.get(i).is_some_and(|h| h.is_focused(window))
            });
        let unit = self.unit;
        self.render_with(unit, window, cx)
    }
}

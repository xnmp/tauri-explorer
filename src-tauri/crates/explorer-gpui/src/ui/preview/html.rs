//! The HTML preview's page zoom (#1332, #1352, #1361; `HtmlPreview.svelte`).
//!
//! The WebView shows a file's HTML in a sandboxed frame: no scripts, no
//! same-origin access, no remote subresources. The shell draws it through
//! the `TextView`'s HTML reader instead, which runs no script and fetches
//! nothing (only `data:` images, `picture::document_source`), so file
//! markup never reaches the shell. As the frame does, the document is laid
//! out as a desktop page and zoom scales it (`domain::html_zoom`): Fit
//! shows the page in full, zooming in magnifies it and the viewport scrolls
//! sideways, about the visible centre (both ways: the page scrolls down
//! in painted pixels, which a zoom rescales). A reload of the same file
//! keeps the zoom; another file starts at Fit. The bar's buttons are Tab
//! stops that Enter and Space press, as `<button>`s.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{fit, pdf::ring, PreviewView};
use crate::domain::button_keys::{ButtonKeys, KeyOutcome};
use crate::domain::html_zoom::{self, Zoom};
use crate::ui::theme::Tokens;

/// The page's default text size and body margin (a browser's).
const PAGE_FONT: f32 = 16.0;
const PAGE_MARGIN: f32 = 8.0;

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
    pub fn focus_html_control(&self, control: HtmlControl, window: &mut Window, cx: &mut App) {
        if let Some(i) = CONTROLS.iter().position(|c| *c == control) {
            if let Some(handle) = self.html.controls.get(i) {
                handle.focus(window, cx);
            }
        }
    }

    /// Whether a bar button holds the keyboard.
    pub fn html_control_focused(&self, window: &Window) -> bool {
        self.html.controls.iter().any(|h| h.is_focused(window))
    }

    /// The zoom choice shown, and the viewport width it was measured at.
    pub fn html_zoom(&self) -> (Zoom, f32) {
        (self.html.zoom, self.html.pane.get())
    }

    /// The HTML document `view` of the file at `path` under its zoom
    /// controls.
    pub(super) fn render_html(
        &mut self,
        path: Option<String>,
        view: AnyElement,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.html.path != path {
            self.html.zoom = Zoom::Fit;
            self.html.path = path;
            self.html.scroll.set_offset(point(px(0.), px(0.)));
            self.html.page_scroll.set_offset(point(px(0.), px(0.)));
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
        let measured = self.html.pane.clone();
        let scroll = self.html.scroll.clone();
        let page_scroll = self.html.page_scroll.clone();
        let anchor = self.html.anchor.clone();
        let weak = cx.entity().downgrade();
        let surface = fit::fit_to_bounds(move |bounds, _, cx| {
            let width = f32::from(bounds.size.width) / unit;
            if (measured.get() - width).abs() > 0.01 {
                measured.set(width);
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
                        .w(px(frame.painted_width.floor() * unit))
                        .h_full()
                        .child(
                            div()
                                .id("preview-html")
                                .test_support()
                                .size_full()
                                .overflow_y_scroll()
                                .track_scroll(&page_scroll)
                                .p(px(PAGE_MARGIN * s * unit))
                                .text_size(px(PAGE_FONT * s * unit))
                                .child(view),
                        ),
                )
                // Laid out after the page: its height at the new scale is
                // known, and the visible centre goes back down to where it
                // was (the frame after shows it there).
                .child(
                    canvas(
                        move |_, _, cx| {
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
                .text_color(tk.c(|t| t.text_secondary))
                .when(text, |d| d.text_size(tk.px(11.)))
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
                .child(glyph.to_string())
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
                            .text_size(tk.px(11.))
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

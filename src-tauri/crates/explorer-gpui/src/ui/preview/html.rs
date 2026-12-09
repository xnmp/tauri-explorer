//! The HTML preview's page zoom (#1332, #1352, #1361; `HtmlPreview.svelte`).
//!
//! The WebView shows a file's HTML in a sandboxed frame: no scripts, no
//! same-origin access, no remote subresources. The shell draws it through
//! the `TextView`'s HTML reader instead, which runs no script and fetches
//! nothing (only `data:` images, `picture::document_source`), so file
//! markup never reaches the shell. As the frame does, the document is laid
//! out as a desktop page and zoom scales it (`domain::html_zoom`): Fit
//! shows the page in full, zooming in magnifies it and the viewport scrolls
//! sideways, about the visible centre. A reload of the same file keeps the
//! zoom; another file starts at Fit.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{fit, PreviewView};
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
    scroll: ScrollHandle,
    /// The viewport's width (design pixels) as last laid out.
    pane: Rc<Cell<f32>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Control {
    ZoomOut,
    ZoomIn,
    Fit,
    Actual,
    Fullscreen,
}

impl PreviewView {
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
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.html.path != path {
            self.html.zoom = Zoom::Fit;
            self.html.path = path;
            self.html.scroll.set_offset(point(px(0.), px(0.)));
        }
        let zoom = self.html.zoom;
        let pane = self.html.pane.get();
        let unit = tk.scale;
        let measured = self.html.pane.clone();
        let scroll = self.html.scroll.clone();
        let weak = cx.entity().downgrade();
        let surface = fit::fit_to_bounds(move |bounds, _, cx| {
            let width = f32::from(bounds.size.width) / unit;
            if (measured.get() - width).abs() > 0.01 {
                measured.set(width);
                // The controls catch up after this frame, which already
                // lays the page out for the new width.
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
                                .p(px(PAGE_MARGIN * s * unit))
                                .text_size(px(PAGE_FONT * s * unit))
                                .child(view),
                        ),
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
            .child(self.html_controls(zoom, pane, tk, cx))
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
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let out = html_zoom::step(zoom, pane, -1);
        let into = html_zoom::step(zoom, pane, 1);
        let button = |control: Control, cx: &mut Context<Self>| {
            let (id, label, glyph, enabled, pressed): (&str, &str, &str, bool, bool) = match control
            {
                Control::ZoomOut => (
                    "html-zoom-out",
                    "Zoom HTML out",
                    "\u{2212}",
                    out.is_some(),
                    false,
                ),
                Control::ZoomIn => ("html-zoom-in", "Zoom HTML in", "+", into.is_some(), false),
                Control::Fit => ("html-fit", "Fit", "Fit", true, zoom == Zoom::Fit),
                Control::Actual => (
                    "html-actual",
                    "100%",
                    "100%",
                    true,
                    zoom == Zoom::Scale(1.0),
                ),
                Control::Fullscreen if self.fullscreen => (
                    "html-fullscreen",
                    "Exit HTML fullscreen",
                    "\u{26f6}",
                    true,
                    false,
                ),
                Control::Fullscreen => (
                    "html-fullscreen",
                    "View HTML fullscreen",
                    "\u{26f6}",
                    true,
                    false,
                ),
            };
            let text = matches!(control, Control::Fit | Control::Actual);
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
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    match control {
                        Control::ZoomOut => {
                            if let Some(next) = out {
                                this.zoom_html(Zoom::Scale(next), cx);
                            }
                        }
                        Control::ZoomIn => {
                            if let Some(next) = into {
                                this.zoom_html(Zoom::Scale(next), cx);
                            }
                        }
                        Control::Fit => this.zoom_html(Zoom::Fit, cx),
                        Control::Actual => this.zoom_html(Zoom::Scale(1.0), cx),
                        Control::Fullscreen => {
                            let on = !this.fullscreen;
                            this.set_fullscreen(on, window, cx);
                        }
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
                    .child(button(Control::ZoomOut, cx))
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
                    .child(button(Control::ZoomIn, cx))
                    .child(button(Control::Fit, cx))
                    .child(button(Control::Actual, cx)),
            )
            .child(button(Control::Fullscreen, cx))
            .into_any_element()
    }

    /// Zooms to `next` about the visible centre.
    pub fn zoom_html(&mut self, next: Zoom, cx: &mut Context<Self>) {
        let unit = crate::ui::theme::Tokens::get(cx).scale;
        let pane = self.html.pane.get();
        let before = html_zoom::frame(self.html.zoom, pane).painted_width.floor();
        let after = html_zoom::frame(next, pane).painted_width.floor();
        let offset = self.html.scroll.offset();
        let left = html_zoom::recentre(-f32::from(offset.x) / unit, pane, before, after);
        self.html.zoom = next;
        self.html
            .scroll
            .set_offset(point(px(-left * unit), offset.y));
        cx.notify();
    }
}

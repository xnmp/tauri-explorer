//! The shell's scrollbar (`ThemeTokens::scrollbar`, spec § 12) over any
//! scroll container: gpui-base's `Scrollbar`, always shown as the WebView's
//! are, styled per instance so a gpui-component theme refresh never resets
//! it.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::ElementExt as _;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarHandle, ScrollbarMode};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::theme::Rgba;
use crate::ui::bevel;
use crate::ui::theme::{hsla, Tokens};

/// A scroller whose offset is a model value (CSS px from the top, shared
/// through `top`) rather than a `ScrollHandle`: the bar reads it and a
/// thumb drag writes it. `content` and `viewport` are CSS px heights.
#[derive(Clone)]
pub struct ModelScroll {
    pub top: Rc<Cell<f32>>,
    pub content: f32,
    pub viewport: f32,
    pub scale: f32,
}

impl ScrollbarHandle for ModelScroll {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        Bounds::new(
            point(px(0.), px(0.)),
            size(px(0.), px(self.viewport * self.scale)),
        )
    }

    fn offset(&self) -> Point<Pixels> {
        point(px(0.), px(-self.top.get() * self.scale))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let max = (self.content - self.viewport).max(0.0);
        let top = -f32::from(offset.y) / self.scale;
        self.top.set(top.clamp(0.0, max));
    }

    fn content_size(&self) -> Size<Pixels> {
        size(px(0.), px(self.content * self.scale))
    }
}

/// A vertical scrollbar laid over the box it is a child of (give that box
/// `.relative()`), driven by `handle`. Addressable as `id` in tests.
pub fn vertical<H: ScrollbarHandle + Clone>(
    id: impl Into<ElementId>,
    handle: &H,
    tk: &Tokens,
) -> impl IntoElement {
    overlay(id, Scrollbar::vertical(handle), handle, true, tk)
}

/// A horizontal scrollbar laid over the box it is a child of.
pub fn horizontal<H: ScrollbarHandle + Clone>(
    id: impl Into<ElementId>,
    handle: &H,
    tk: &Tokens,
) -> impl IntoElement {
    overlay(id, Scrollbar::horizontal(handle), handle, false, tk)
}

/// Whether the bar along that axis shows: its content overflows the
/// viewport (gpui-base hides it otherwise), as of the last layout.
pub fn shows<H: ScrollbarHandle>(handle: &H, vertical: bool) -> bool {
    let (content, viewport) = (handle.content_size(), handle.viewport_bounds().size);
    if vertical {
        overflows(content.height.into(), viewport.height.into())
    } else {
        overflows(content.width.into(), viewport.width.into())
    }
}

/// WebKit compares a scroller's `scrollHeight` with its `clientHeight`,
/// both snapped to whole pixels, so content a fraction of a pixel past
/// the box (19 rows at 44.8px in 851px, PIX-3(b)) does not overflow.
fn overflows(content: f32, viewport: f32) -> bool {
    content.round() > viewport.round()
}

fn overlay<H: ScrollbarHandle + Clone>(
    id: impl Into<ElementId>,
    bar: Scrollbar,
    handle: &H,
    vertical: bool,
    tk: &Tokens,
) -> impl IntoElement {
    let scroller = handle.clone();
    let (seen, showing) = (handle.clone(), shows(handle, vertical));
    Overlay {
        id: id.into(),
        bar,
        showing,
        settled: Rc::new(move || showing || !shows(&seen, vertical)),
        step: Rc::new(move |by| scroller.set_offset(stepped(&scroller, vertical, by))),
        vertical,
        tk: *tk,
    }
}

/// How far an arrow button scrolls (design pixels).
const ARROW_STEP: f32 = 48.0;

/// `handle`'s offset moved `by` along the axis, kept within its content.
fn stepped<H: ScrollbarHandle>(handle: &H, vertical: bool, by: Pixels) -> Point<Pixels> {
    let (at, content) = (handle.offset(), handle.content_size());
    let viewport = handle.viewport_bounds().size;
    let moved = |at: Pixels, room: Pixels| (at - by).clamp(-room.max(px(0.)), px(0.));
    if vertical {
        point(at.x, moved(at.y, content.height - viewport.height))
    } else {
        point(moved(at.x, content.width - viewport.width), at.y)
    }
}

/// The bar and its strip, drawn once the layout's corner radius is known:
/// the track keeps 1.2 × `--layout-radius` clear at both ends, so even the
/// hovered thumb, whose ends move 2px out, clears a rounded card's corners
/// (`+page.svelte` `::-webkit-scrollbar-track { margin }`, #2200, #2245).
#[derive(IntoElement)]
struct Overlay {
    id: ElementId,
    bar: Scrollbar,
    showing: bool,
    /// Whether this frame's content, once laid out, has the bar it needs. Only
    /// a missing one is a fault to redraw for: its room can narrow the content
    /// to fit again, and going back would then never end.
    settled: Rc<dyn Fn() -> bool>,
    /// Scrolls by a distance (the arrow buttons).
    step: Rc<dyn Fn(Pixels)>,
    vertical: bool,
    tk: Tokens,
}

impl RenderOnce for Overlay {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let margin = match self.tk.bevel {
            // The arrow buttons' room.
            Some(_) => self.tk.px(self.tk.scrollbar().gutter),
            None => self
                .tk
                .px(crate::ui::layout::tokens(window, cx).radius * 1.2),
        };
        let settled = self.settled;
        bar_overlay(
            self.id,
            self.bar.track_margin(margin),
            self.showing,
            self.step,
            self.vertical,
            &self.tk,
        )
        // The strip, the arrows and the content's room for them were chosen
        // from the last frame's sizes.
        .on_prepaint(move |_, window, _| {
            if !settled() {
                crate::ui::redraw_after_frame(window);
            }
        })
    }
}

fn bar_overlay(
    id: ElementId,
    bar: Scrollbar,
    showing: bool,
    step: Rc<dyn Fn(Pixels)>,
    vertical: bool,
    tk: &Tokens,
) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
    let spec = tk.scrollbar();
    let gutter = tk.px(spec.gutter);
    let rest = tk.px(spec.rest_width);
    let wide = tk.px(spec.hover_width);
    let mid = tk.px(spec.scroller_width);
    let inset = |w: Pixels| (gutter - w) / 2.;
    let thumb = |c: Rgba| hsla(tk.bevel.map_or(c, |b| b.face));
    let (rest_bg, hover_bg) = (thumb(spec.rest_color), thumb(spec.hover_color));
    let scroller_bg = thumb(spec.scroller_color);
    // The strip the bar owns while it shows. Content must stay out of it;
    // the layout-invariant tests find it as `scrollbar-strip`.
    let strip = showing.then(|| {
        let strip = div().id("scrollbar-strip").test_support().absolute();
        let strip = if vertical {
            strip.top_0().bottom_0().right_0().w(gutter)
        } else {
            strip.left_0().right_0().bottom_0().h(gutter)
        };
        // The dithered track of a bar with 3D edges.
        strip.when_some(tk.bevel, |d, b| {
            let dither = checkerboard(hsla(b.light), f32::from(tk.px(1.)));
            d.bg(hsla(b.face)).child(div().size_full().bg(dither))
        })
    });
    let arrows = tk.bevel.filter(|_| showing).map(|b| {
        let arrow = |id: &'static str, glyph: &'static str, by: f32| {
            let (step, by) = (step.clone(), tk.px(by.abs()) * by.signum());
            let el = div().id(id).test_support().absolute().size(gutter);
            bevel::button(el, true, &b, tk)
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                    step(by);
                    window.refresh();
                })
                .child(bevel::glyph(glyph, &b, tk))
        };
        if vertical {
            [
                arrow("scroll-up", "scroll-up", -ARROW_STEP)
                    .top_0()
                    .right_0(),
                arrow("scroll-down", "scroll-down", ARROW_STEP)
                    .bottom_0()
                    .right_0(),
            ]
        } else {
            [
                arrow("scroll-left", "scroll-left", -ARROW_STEP)
                    .bottom_0()
                    .left_0(),
                arrow("scroll-right", "scroll-right", ARROW_STEP)
                    .bottom_0()
                    .right_0(),
            ]
        }
    });
    let edges = tk
        .bevel
        .map(|b| bevel::edge(bevel::Edge::Raised, &b, tk))
        .unwrap_or_default();
    let radius = if tk.bevel.is_some() { px(0.) } else { gutter };
    div()
        .id(id)
        .test_support()
        .absolute()
        .inset_0()
        .children(strip)
        .child(
            bar.mode(ScrollbarMode::Always)
                .viewport_from_layout()
                .styles(move |s| {
                    s.thumb_edges(edges)
                        .track(|t| t.bg(transparent_black()).width(gutter))
                        .track_hover(|t| t.bg(transparent_black()))
                        .track_active(|t| {
                            t.bg(transparent_black()).border_color(transparent_black())
                        })
                        .thumb(|t| t.bg(rest_bg).width(rest).inset(inset(rest)).radius(radius))
                        // The pointer anywhere over the scroller (not on the
                        // thumb): `:hover::-webkit-scrollbar-thumb`.
                        .thumb_scroller_hover(|t| {
                            t.bg(scroller_bg)
                                .width(mid)
                                .inset(inset(mid))
                                .radius(radius)
                        })
                        .thumb_hover(|t| {
                            t.bg(hover_bg).width(wide).inset(inset(wide)).radius(radius)
                        })
                        .thumb_active(|t| {
                            t.bg(hover_bg).width(wide).inset(inset(wide)).radius(radius)
                        })
                }),
        )
        .children(arrows.into_iter().flatten())
}

/// `content` filling its box with a vertical bar over its right edge.
pub fn with_vertical<H: ScrollbarHandle + Clone>(
    content: impl IntoElement,
    id: impl Into<ElementId>,
    handle: &H,
    tk: &Tokens,
) -> AnyElement {
    with_vertical_above(px(0.), content, id, handle, tk)
}

/// [`with_vertical`], the bar ending `bottom` above the box's own.
pub fn with_vertical_above<H: ScrollbarHandle + Clone>(
    bottom: Pixels,
    content: impl IntoElement,
    id: impl Into<ElementId>,
    handle: &H,
    tk: &Tokens,
) -> AnyElement {
    let bar = div().absolute().inset_0().bottom(bottom);
    div()
        .relative()
        .size_full()
        .child(content)
        .child(bar.child(vertical(id, handle, tk)))
        .into_any_element()
}

/// `content` filling its box with a horizontal bar over its bottom edge.
pub fn with_horizontal<H: ScrollbarHandle + Clone>(
    content: impl IntoElement,
    id: impl Into<ElementId>,
    handle: &H,
    tk: &Tokens,
) -> AnyElement {
    div()
        .relative()
        .size_full()
        .child(content)
        .child(horizontal(id, handle, tk))
        .into_any_element()
}

/// The square two opaque bars leave between them, of a side that is zero
/// where the bars are only thumbs and may cross.
pub fn corner(both: bool, tk: &Tokens) -> (Pixels, Div) {
    let face = tk.bevel.filter(|_| both);
    let side = face.map_or(px(0.), |_| tk.px(tk.scrollbar().gutter));
    let square = div()
        .absolute()
        .right_0()
        .bottom_0()
        .size(side)
        .when_some(face, |d, b| d.bg(hsla(b.face)));
    (side, square)
}

/// Which gutters a two-way scroller reserves, from its content and viewport
/// sizes alone (CSS's scrollbar layout): vertical when the content is taller
/// than the viewport; horizontal when it is wider than what the vertical
/// gutter leaves; and a horizontal gutter can in turn make a nearly fitting
/// column overflow. Computed in one pass from sizes that the gutters do not
/// change, so the answer cannot oscillate between frames.
pub fn gutters(content: (f32, f32), viewport: (f32, f32), gutter: f32) -> (bool, bool) {
    let (cw, ch) = content;
    let (vw, vh) = viewport;
    let mut vertical = overflows(ch, vh);
    let horizontal = overflows(cw, vw - if vertical { gutter } else { 0.0 });
    if horizontal && !vertical {
        vertical = overflows(ch, vh - gutter);
    }
    (vertical, horizontal)
}

#[cfg(test)]
mod tests {
    use super::gutters;

    #[test]
    fn gutters_follow_css_and_settle_in_the_tight_band() {
        assert_eq!(gutters((100., 100.), (200., 200.), 8.), (false, false));
        assert_eq!(gutters((100., 300.), (200., 200.), 8.), (true, false));
        assert_eq!(gutters((300., 100.), (200., 200.), 8.), (false, true));
        // Within 8px both ways: one gutter brings on the other, once.
        assert_eq!(gutters((196., 204.), (200., 200.), 8.), (true, true));
        assert_eq!(gutters((204., 196.), (200., 200.), 8.), (true, true));
        assert_eq!(gutters((196., 196.), (200., 200.), 8.), (false, false));
        // The same inputs give the same answer: nothing to oscillate.
        let once = gutters((199., 201.), (200., 200.), 8.);
        assert_eq!(gutters((199., 201.), (200., 200.), 8.), once);
        // Snapped as WebKit's scroll sizes are: 851.2px of rows in 851px.
        assert_eq!(gutters((100., 851.2), (200., 851.), 8.), (false, false));
        assert_eq!(gutters((100., 851.6), (200., 851.), 8.), (true, false));
    }
}

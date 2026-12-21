//! The shell's scrollbar (`ThemeTokens::scrollbar`, spec § 12) over any
//! scroll container: gpui-base's `Scrollbar`, always shown as the WebView's
//! are, styled per instance so a gpui-component theme refresh never resets
//! it.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::scroll::{Scrollbar, ScrollbarHandle, ScrollbarMode};
use gpui_kit::*;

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
    overlay(
        id,
        Scrollbar::vertical(handle),
        shows(handle, true),
        true,
        tk,
    )
}

/// A horizontal scrollbar laid over the box it is a child of.
pub fn horizontal<H: ScrollbarHandle + Clone>(
    id: impl Into<ElementId>,
    handle: &H,
    tk: &Tokens,
) -> impl IntoElement {
    overlay(
        id,
        Scrollbar::horizontal(handle),
        shows(handle, false),
        false,
        tk,
    )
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

fn overlay(
    id: impl Into<ElementId>,
    bar: Scrollbar,
    showing: bool,
    vertical: bool,
    tk: &Tokens,
) -> impl IntoElement {
    Overlay {
        id: id.into(),
        bar,
        showing,
        vertical,
        tk: *tk,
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
    vertical: bool,
    tk: Tokens,
}

impl RenderOnce for Overlay {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let margin = self
            .tk
            .px(crate::ui::layout::tokens(window, cx).radius * 1.2);
        bar_overlay(
            self.id,
            self.bar.track_margin(margin),
            self.showing,
            self.vertical,
            &self.tk,
        )
    }
}

fn bar_overlay(
    id: ElementId,
    bar: Scrollbar,
    showing: bool,
    vertical: bool,
    tk: &Tokens,
) -> impl IntoElement {
    let spec = tk.t.scrollbar();
    let gutter = tk.px(spec.gutter);
    let rest = tk.px(spec.rest_width);
    let wide = tk.px(spec.hover_width);
    let mid = tk.px(spec.scroller_width);
    let inset = |w: Pixels| (gutter - w) / 2.;
    let (rest_bg, hover_bg) = (hsla(spec.rest_color), hsla(spec.hover_color));
    let scroller_bg = hsla(spec.scroller_color);
    // The strip the bar owns while it shows. Content must stay out of it;
    // the layout-invariant tests find it as `scrollbar-strip`.
    let strip = showing.then(|| {
        let strip = div().id("scrollbar-strip").test_support().absolute();
        if vertical {
            strip.top_0().bottom_0().right_0().w(gutter)
        } else {
            strip.left_0().right_0().bottom_0().h(gutter)
        }
    });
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
                    s.track(|t| t.bg(transparent_black()).width(gutter))
                        .track_hover(|t| t.bg(transparent_black()))
                        .track_active(|t| {
                            t.bg(transparent_black()).border_color(transparent_black())
                        })
                        .thumb(|t| t.bg(rest_bg).width(rest).inset(inset(rest)).radius(gutter))
                        // The pointer anywhere over the scroller (not on the
                        // thumb): `:hover::-webkit-scrollbar-thumb`.
                        .thumb_scroller_hover(|t| {
                            t.bg(scroller_bg)
                                .width(mid)
                                .inset(inset(mid))
                                .radius(gutter)
                        })
                        .thumb_hover(|t| {
                            t.bg(hover_bg).width(wide).inset(inset(wide)).radius(gutter)
                        })
                        .thumb_active(|t| {
                            t.bg(hover_bg).width(wide).inset(inset(wide)).radius(gutter)
                        })
                }),
        )
}

/// `content` filling its box with a vertical bar over its right edge.
pub fn with_vertical<H: ScrollbarHandle + Clone>(
    content: impl IntoElement,
    id: impl Into<ElementId>,
    handle: &H,
    tk: &Tokens,
) -> AnyElement {
    div()
        .relative()
        .size_full()
        .child(content)
        .child(vertical(id, handle, tk))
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

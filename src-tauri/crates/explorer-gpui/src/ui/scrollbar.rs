//! The shell's scrollbar (`ThemeTokens::scrollbar`, spec § 12) over any
//! scroll container: gpui-base's `Scrollbar`, always shown as the WebView's
//! are, styled per instance so a gpui-component theme refresh never resets
//! it.

use gpui_kit::component::scroll::{Scrollbar, ScrollbarHandle, ScrollbarMode};
use gpui_kit::*;

use crate::ui::theme::{hsla, Tokens};

/// A vertical scrollbar laid over the box it is a child of (give that box
/// `.relative()`), driven by `handle`. Addressable as `id` in tests.
pub fn vertical<H: ScrollbarHandle + Clone>(
    id: impl Into<ElementId>,
    handle: &H,
    tk: &Tokens,
) -> impl IntoElement {
    overlay(id, Scrollbar::vertical(handle), tk)
}

/// A horizontal scrollbar laid over the box it is a child of.
pub fn horizontal<H: ScrollbarHandle + Clone>(
    id: impl Into<ElementId>,
    handle: &H,
    tk: &Tokens,
) -> impl IntoElement {
    overlay(id, Scrollbar::horizontal(handle), tk)
}

fn overlay(id: impl Into<ElementId>, bar: Scrollbar, tk: &Tokens) -> impl IntoElement {
    let spec = tk.t.scrollbar();
    let gutter = tk.px(spec.gutter);
    let rest = tk.px(spec.rest_width);
    let wide = tk.px(spec.hover_width);
    let inset = |w: Pixels| (gutter - w) / 2.;
    let (rest_bg, hover_bg) = (hsla(spec.rest_color), hsla(spec.hover_color));
    div()
        .id(id.into())
        .test_support()
        .absolute()
        .inset_0()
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

/// Repaints once layout disagrees with the gutter this frame reserved: the
/// overflow it reads is the previous frame's, so a folder that starts to
/// overflow would otherwise wait for the next input to make room. Place it
/// after the scroller, so its prepaint sees the scroller's new layout.
pub fn gutter_watch(reserved: bool, overflows: impl Fn() -> bool + 'static) -> impl IntoElement {
    canvas(
        move |_, window, _| {
            if overflows() != reserved {
                window.refresh();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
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
    let mut vertical = ch > vh;
    let horizontal = cw > vw - if vertical { gutter } else { 0.0 };
    if horizontal && !vertical {
        vertical = ch > vh - gutter;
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
    }
}

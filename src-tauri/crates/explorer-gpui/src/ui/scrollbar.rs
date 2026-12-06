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
                        .track_active(|t| t.bg(transparent_black()).border_color(transparent_black()))
                        .thumb(|t| t.bg(rest_bg).width(rest).inset(inset(rest)).radius(gutter))
                        .thumb_hover(|t| t.bg(hover_bg).width(wide).inset(inset(wide)).radius(gutter))
                        .thumb_active(|t| t.bg(hover_bg).width(wide).inset(inset(wide)).radius(gutter))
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

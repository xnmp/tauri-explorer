//! Lists whose rows sit at fractional pitches, as WebKit lays them out
//! (batch PQO `PX2-N4`, batch FRAC). GPUI rounds every authored length to
//! the device grid before layout (`vendor/gpui-pre/src/taffy.rs`), and
//! `uniform_list` rounds its measured row height, so rows authored at
//! 61px step 85 or 86px at 140% where WebKit steps 85.4 and the list
//! drifts a pixel every few rows. Here every row is a `relative` share of
//! one authored column height, so each edge rounds where WebKit's does.
//!
//! Only the rows a view meets, and [`OVERSCAN`] either side, are built;
//! two spacers stand for the rest, so a frame costs the rows in view, not
//! the list ([`Rows::window`]). The row model is
//! [`crate::domain::row_window::Rows`]: the heights in design px, one per
//! row, from the WebView's CSS.
//!
//! The API: [`column`] builds the rows, [`scroll_top`] reads a scroller's
//! offset in design px as layout clamps it, and [`reveal`] scrolls a span
//! into view as `scrollIntoView({ block: "nearest" })` does.

use std::ops::Range;

use gpui_kit::*;

use crate::domain::row_window::Rows;
use crate::domain::tile_motion::reveal_target;
use crate::ui::theme::Tokens;

/// Rows built past each edge of the view.
pub const OVERSCAN: usize = 3;

/// The column of `rows` with only `shown` built: `build(k, height)` draws
/// row `k` and gives `height` (its share of the column) to the row's
/// `.h()`, with `flex_none`. The rows before and after `shown` are two
/// spacers. The column is `rows.total()` design px tall, one authored
/// length.
pub fn column(
    rows: &Rows,
    shown: Range<usize>,
    tk: &Tokens,
    mut build: impl FnMut(usize, DefiniteLength) -> AnyElement,
) -> Div {
    // Layout rounds the column's height to the device grid, so the rows'
    // shares are of that rounded height, in zoomed px: each row keeps its
    // exact zoomed position and the spacer below absorbs the rounding
    // (shares of the unrounded total scaled every row with it, half a
    // pixel off by the column's end).
    let laid = f32::from(tk.px(rows.total()));
    let share = |h: f32| relative(if laid > 0. { h * tk.scale / laid } else { 0. });
    let end = shown.end.min(rows.len());
    let start = shown.start.min(end);
    let below = if laid > 0. {
        (1. - rows.top(end) * tk.scale / laid).max(0.)
    } else {
        0.
    };
    div()
        .w_full()
        .flex_none()
        .h(px(laid))
        .flex()
        .flex_col()
        .child(div().flex_none().h(share(rows.top(start))))
        .children((start..end).map(|k| build(k, share(rows.bottom(k) - rows.top(k)))))
        .child(div().flex_none().h(relative(below)))
}

/// `handle`'s scroll top in design px at `zoom`, for `content` design px
/// shown in a `view` design px tall: clamped as layout clamps it (a wheel
/// step past the end, or rows that went away, leave the offset beyond the
/// content until the next layout).
pub fn scroll_top(handle: &ScrollHandle, content: f32, view: f32, zoom: f32) -> f32 {
    let max = (content - view).max(0.);
    let top = -f32::from(handle.offset().y) / zoom;
    if top.is_finite() {
        top.clamp(0., max)
    } else {
        0.
    }
}

/// `element.scrollIntoView({ block: "nearest" })` for the span
/// `top..bottom` (design px from the scrolled content's top): the least
/// scroll that shows it, from `current` in a `view` design px tall.
pub fn reveal(handle: &ScrollHandle, current: f32, view: f32, top: f32, bottom: f32, zoom: f32) {
    if let Some(to) = reveal_target(current, view, top, bottom) {
        let x = handle.offset().x;
        handle.set_offset(point(x, px(-to * zoom)));
    }
}

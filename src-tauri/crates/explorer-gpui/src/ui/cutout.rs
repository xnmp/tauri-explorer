//! GPUI rendering for cutout openings and the glass tab strip (#2628, #2655).
//!
//! Draws any opening (file pane, Miller column, preview, terminal, source
//! control) from [`Cutout`] tokens and [`domain::cutout_shape`]:
//! 1. A glass tint quad filling the opening's resolved vertical span.
//! 2. The opening's content, inset vertically to clear any top/bottom notches.
//! 3. A non-interactive cutout overlay painting the solid frame mask, crisp rim
//!    edge line, and soft recessed inner shadow using 9-slice cached rasters
//!    (corners are keyed without the opening's width/height so resizes are
//!    cache hits).
//! 4. Interactive notch children (address bar / folder title, single-tab window
//!    controls, status bar) positioned on top of the solid notch frame and
//!    measured during prepaint so the overlay matches their exact size on the
//!    same frame with zero flicker.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::ElementExt as _;
use gpui_kit::*;

use crate::domain::cutout_shape::{
    plan_slices, rasterize_grip_bulge, rasterize_region, rasterize_tab_strip, GripBulge, Notch,
    Notches, OpeningPaint, ResolvedOpening, SlicePlan, SliceRect, TabStripPaint, TabStripShape,
};
use crate::domain::layout::{over_any, Cutout};
use crate::domain::theme::Rgba;
use crate::ui::theme::{hsla, Tokens};

/// Room between a top notch's contents and its curved side.
const NOTCH_PAD: f32 = 10.0;

/// Notch children placed into an opening's corners.
#[derive(Default)]
pub struct OpeningNotches {
    pub top_left: Option<AnyElement>,
    pub top_right: Option<AnyElement>,
    pub bottom_right: Option<AnyElement>,
    /// Told how wide `top_left` may grow, in design pixels.
    pub top_left_room: Option<Rc<Cell<f32>>>,
}

/// Optional overrides when notches are rendered by a parent container
/// (e.g. an address bar spanning over Miller columns into the file list's
/// top-left notch).
#[derive(Clone, Default)]
pub struct NotchHints {
    /// External measured bounds for top-left notch, minus `top_left_offset_x`.
    pub tl_override: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
    /// Horizontal CSS-pixel width of sibling panels to the left of this opening
    /// under the shared top-left notch.
    pub top_left_offset_x: f32,
    /// External measured bounds for top-right notch.
    pub tr_override: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
    /// External measured bounds for bottom-right notch.
    pub br_override: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
    /// Whether this opening has a top notch (reserves top content padding).
    pub reserve_top: bool,
    /// Whether this opening has a bottom notch (reserves bottom content padding).
    pub reserve_bottom: bool,
    /// Minimum horizontal padding added to measured notch widths so content
    /// stays clear of the notch's convex curve.
    pub pad_x: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Corner,
    Full,
    TabStrip,
    Grip,
}

impl Slot {
    const fn cap(self) -> usize {
        match self {
            Slot::Corner => 48,
            Slot::Full => 4,
            Slot::TabStrip => 1,
            Slot::Grip => 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CacheKey {
    Corner {
        which: u8,
        notch_w: i32,
        notch_h: i32,
        radii: [i32; 3],
        paint: PaintKey,
        scale_milli: u32,
    },
    Full {
        w: i32,
        h: i32,
        notches: [(i32, i32); 4],
        radii: [i32; 3],
        paint: PaintKey,
        scale_milli: u32,
    },
    TabStrip {
        w: i32,
        base: i32,
        raise: i32,
        wr: i32,
        sr: i32,
        active: Option<(i32, i32)>,
        first: bool,
        tr: i32,
        tf: i32,
        left_inset: i32,
        strip_end: Option<i32>,
        paint: [Rgba; 3],
        edge_w: i32,
        scale_milli: u32,
    },
    Grip {
        bulge: [i32; 4],
        sides: [bool; 2],
        across: bool,
        paint: PaintKey,
        scale_milli: u32,
    },
}

/// `bounds` on whole device pixels: an opening's pieces are drawn apart, and
/// on fractions of a pixel (a zoomed window's) their edge lines miss each
/// other by one.
fn snapped(bounds: Bounds<Pixels>, device: f32) -> Bounds<Pixels> {
    let snap = |v: Pixels| px((f32::from(v) * device).round() / device);
    Bounds::from_corners(
        point(snap(bounds.left()), snap(bounds.top())),
        point(snap(bounds.right()), snap(bounds.bottom())),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PaintKey {
    frame: Rgba,
    edge: Rgba,
    edge_w: i32,
    shadow: Rgba,
    shadow_blur: i32,
    shadow_dy: i32,
}

impl PaintKey {
    fn from(p: &OpeningPaint) -> Self {
        Self {
            frame: p.frame,
            edge: p.edge,
            edge_w: (p.edge_width * 100.0).round() as i32,
            shadow: p.shadow,
            shadow_blur: (p.shadow_blur * 10.0).round() as i32,
            shadow_dy: (p.shadow_dy * 10.0).round() as i32,
        }
    }
}

type Entry = (u64, Slot, CacheKey, Arc<RenderImage>);

thread_local! {
    static CACHE: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
}

/// Drops cached cutout rasters for a closed window.
pub fn forget_window(id: u64) {
    CACHE.with(|c| c.borrow_mut().retain(|(w, ..)| *w != id));
}

fn to_render_image(width: u32, height: u32, mut rgba: Vec<u8>) -> Option<Arc<RenderImage>> {
    if width == 0 || height == 0 {
        return None;
    }
    for p in rgba.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    let buf = image::ImageBuffer::from_raw(width, height, rgba)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buf)])))
}

fn cached_image(
    window: &mut Window,
    slot: Slot,
    key: CacheKey,
    build: impl FnOnce() -> Option<(u32, u32, Vec<u8>)>,
) -> Option<Arc<RenderImage>> {
    let win_id = window.window_handle().window_id().as_u64();
    let hit = CACHE.with_borrow_mut(|cache| {
        let pos = cache
            .iter()
            .position(|(w, s, k, _)| *w == win_id && *s == slot && *k == key)?;
        cache[pos..].rotate_left(1);
        cache.last().map(|(.., img)| img.clone())
    });
    if hit.is_some() {
        return hit;
    }
    let (w, h, rgba) = build()?;
    let img = to_render_image(w, h, rgba)?;
    let evicted = CACHE.with_borrow_mut(|cache| {
        cache.push((win_id, slot, key, img.clone()));
        let mut count = 0usize;
        let mut first_idx = None;
        for (i, (w, s, ..)) in cache.iter().enumerate() {
            if *w == win_id && *s == slot {
                if first_idx.is_none() {
                    first_idx = Some(i);
                }
                count += 1;
            }
        }
        if count > slot.cap() {
            first_idx.map(|i| cache.remove(i).3)
        } else {
            None
        }
    });
    if let Some(old) = evicted {
        let _ = window.drop_image(old);
    }
    Some(img)
}

/// Attaches optional interactive notch children at `el`'s corners, measuring
/// each into its `Cell` during prepaint and optionally requesting a redraw
/// when a notch's width changes (used by inline Miller/SCM coordination).
#[allow(clippy::too_many_arguments)]
pub fn attach_notches(
    mut el: Stateful<Div>,
    cutout: Cutout,
    notches: OpeningNotches,
    tl_m: Rc<Cell<Option<Bounds<Pixels>>>>,
    tr_m: Rc<Cell<Option<Bounds<Pixels>>>>,
    br_m: Rc<Cell<Option<Bounds<Pixels>>>>,
    redraw_on_change: bool,
    tk: &Tokens,
) -> Stateful<Div> {
    if notches.top_left.is_none() {
        tl_m.set(None);
    }
    if notches.top_right.is_none() {
        tr_m.set(None);
    }
    if notches.bottom_right.is_none() {
        br_m.set(None);
    }
    let record =
        move |cell: Rc<Cell<Option<Bounds<Pixels>>>>, b: Bounds<Pixels>, window: &mut Window| {
            let prev = cell.replace(Some(b));
            if redraw_on_change && prev.map(|p| p.size.width) != Some(b.size.width) {
                crate::ui::redraw_after_frame(window);
            }
        };
    // One row, so a long address bar gives way to the window's buttons.
    let (tl, tr) = (notches.top_left, notches.top_right);
    let (room, scale) = (notches.top_left_room, tk.scale);
    if tl.is_some() || tr.is_some() {
        let side = || div().h_full().flex().items_center();
        el = el.child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(tk.px(cutout.notch_height))
                .flex()
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .on_prepaint(move |b, w, _| {
                            if let Some(room) = &room {
                                crate::ui::record_width(room, b, scale, w);
                            }
                        })
                        .children(tl.map(|tl| {
                            side()
                                .min_w_0()
                                .pr(tk.px(NOTCH_PAD))
                                .on_prepaint(move |b, w, _| record(tl_m.clone(), b, w))
                                .child(tl)
                        })),
                )
                .children(tr.map(|tr| {
                    side()
                        .flex_none()
                        .pl(tk.px(NOTCH_PAD))
                        .on_prepaint(move |b, w, _| record(tr_m.clone(), b, w))
                        .child(tr)
                })),
        );
    }
    if let Some(br) = notches.bottom_right {
        let m = br_m;
        el = el.child(
            div()
                .absolute()
                .bottom_0()
                .right_0()
                .h(tk.px(cutout.status_notch_height))
                .max_w_full()
                .flex()
                .items_center()
                .pl(tk.px(20.0))
                .pr(tk.px(12.0))
                .on_prepaint(move |b, w, _| record(m.clone(), b, w))
                .child(br),
        );
    }
    el
}

/// Overlays interactive notch chrome on a pane that hosts its own inline
/// Miller/SCM sibling openings to the left of its file list.
#[allow(clippy::too_many_arguments)]
pub fn overlay_notches(
    id: impl Into<ElementId>,
    cutout: Cutout,
    inner: AnyElement,
    notches: OpeningNotches,
    tl_m: Rc<Cell<Option<Bounds<Pixels>>>>,
    tr_m: Rc<Cell<Option<Bounds<Pixels>>>>,
    br_m: Rc<Cell<Option<Bounds<Pixels>>>>,
    tk: &Tokens,
) -> Stateful<Div> {
    let host = div()
        .id(id)
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .size_full()
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .size_full()
                .child(inner),
        );
    attach_notches(host, cutout, notches, tl_m, tr_m, br_m, true, tk)
}

/// Wraps `content` in a cutout opening with optional corner notches.
///
/// The glass tint paints behind `content`; the solid frame mask, rim edge line
/// and recessed inner shadow paint over the perimeter; and the interactive
/// notch children sit on top of their solid notch corners.
#[allow(clippy::too_many_arguments)]
pub fn opening(
    id: impl Into<ElementId>,
    cutout: Cutout,
    focused: bool,
    under: Rgba,
    notches: OpeningNotches,
    hints: NotchHints,
    content: AnyElement,
    tk: &Tokens,
) -> Stateful<Div> {
    let zoom = tk.scale;
    let has_top = notches.top_left.is_some() || notches.top_right.is_some() || hints.reserve_top;
    let has_bottom = notches.bottom_right.is_some() || hints.reserve_bottom;

    let tl_measured: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::default();
    let tr_measured: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::default();
    let br_measured: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::default();

    let glass_fill = {
        let raw = if focused {
            cutout.fill_focused
        } else {
            cutout.fill_unfocused
        };
        if under.3 < 255 {
            raw
        } else {
            over_any(raw, under)
        }
    };

    let resolve_from_measured = {
        let tl_m = hints
            .tl_override
            .clone()
            .unwrap_or_else(|| tl_measured.clone());
        let tr_m = hints
            .tr_override
            .clone()
            .unwrap_or_else(|| tr_measured.clone());
        let br_m = hints
            .br_override
            .clone()
            .unwrap_or_else(|| br_measured.clone());
        let tl_offset = hints.top_left_offset_x;
        let pad_x = hints.pad_x;
        move |bounds: Bounds<Pixels>, device: f32| -> ResolvedOpening {
            let whole = |css: f32| (css * zoom * device).ceil() / (zoom * device);
            let w_css = (f32::from(bounds.size.width) / zoom).max(0.0);
            let h_css = (f32::from(bounds.size.height) / zoom).max(0.0);
            let tl_w = tl_m.get().map(|b| {
                let w = f32::from(b.size.width) / zoom + pad_x - tl_offset;
                if tl_offset <= 0.0 {
                    return whole(w.max(0.0));
                }
                // What is left of a notch the panels beside this one already
                // cover: nothing while only its padding reaches over, else
                // room for its two curves.
                let curves = cutout.notch_outer_radius + cutout.notch_inner_radius;
                if w <= pad_x + NOTCH_PAD {
                    0.0
                } else {
                    whole(w.max(curves))
                }
            });
            let tr_w = tr_m
                .get()
                .map(|b| whole(f32::from(b.size.width) / zoom + pad_x));
            let br_w = br_m
                .get()
                .map(|b| whole(f32::from(b.size.width) / zoom + pad_x));
            let req = Notches {
                top_left: tl_w
                    .filter(|&w| w > 0.5)
                    .map(|w| Notch::new(w, whole(cutout.notch_height))),
                top_right: tr_w
                    .filter(|&w| w > 0.5)
                    .map(|w| Notch::new(w, whole(cutout.notch_height))),
                bottom_left: None,
                bottom_right: br_w
                    .filter(|&w| w > 0.5)
                    .map(|w| Notch::new(w, whole(cutout.status_notch_height))),
            };
            ResolvedOpening::resolve(w_css, h_css, cutout.radii(), req)
        }
    };

    // 1. Background glass layer (paints inside the opening's resolved vertical span).
    let bg_resolve = resolve_from_measured.clone();
    let bg_layer = canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let bounds = snapped(bounds, window.scale_factor());
            let resolved = bg_resolve(bounds, window.scale_factor());
            let (y0, y1) = resolved.opening_y();
            let rect = Bounds::from_corners(
                point(bounds.origin.x, bounds.origin.y + px(y0 * zoom)),
                point(
                    bounds.origin.x + bounds.size.width,
                    bounds.origin.y + px(y1 * zoom),
                ),
            );
            let r = px(cutout.opening_radius * zoom);
            window.paint_quad(quad(
                rect,
                Corners::all(r),
                hsla(glass_fill),
                px(0.0),
                transparent_black(),
                BorderStyle::Solid,
            ));
        },
    )
    .absolute()
    .inset_0();

    // 2. Cutout overlay (solid frame mask, crisp rim line, soft inner shadow).
    let ov_resolve = resolve_from_measured;
    let overlay_layer = canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let bounds = snapped(bounds, window.scale_factor());
            let resolved = ov_resolve(bounds, window.scale_factor());
            paint_opening_overlay(bounds, &resolved, &cutout.paint(), zoom, window);
        },
    )
    .absolute()
    .inset_0();

    // 3. Content container padded vertically to clear top/bottom notches.
    let top_pad = if has_top {
        tk.px(cutout.notch_height)
    } else {
        px(0.0)
    };
    let bot_pad = if has_bottom {
        tk.px(cutout.status_notch_height)
    } else {
        px(0.0)
    };

    let el = div()
        .id(id)
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .child(bg_layer)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .flex()
                .flex_col()
                .pt(top_pad)
                .pb(bot_pad)
                .child(content),
        )
        .child(overlay_layer);

    attach_notches(
        el,
        cutout,
        notches,
        tl_measured,
        tr_measured,
        br_measured,
        false,
        tk,
    )
}

fn paint_opening_overlay(
    bounds: Bounds<Pixels>,
    resolved: &ResolvedOpening,
    paint: &OpeningPaint,
    zoom: f32,
    window: &mut Window,
) {
    if resolved.width <= 1.0 || resolved.height <= 1.0 {
        return;
    }
    let scale = zoom * window.scale_factor();
    let scale_milli = (scale * 1000.0).round() as u32;
    let pkey = PaintKey::from(paint);
    let rkey = [
        (resolved.radii.opening * 10.0).round() as i32,
        (resolved.radii.notch_outer * 10.0).round() as i32,
        (resolved.radii.notch_inner * 10.0).round() as i32,
    ];

    // Fill collapsed top/bottom bands with solid frame colour.
    if resolved.top_inset > 0.0 {
        let band = Bounds::from_corners(
            bounds.origin,
            point(
                bounds.origin.x + bounds.size.width,
                bounds.origin.y + px(resolved.top_inset * zoom),
            ),
        );
        window.paint_quad(fill(band, hsla(paint.frame)));
    }
    if resolved.bottom_inset > 0.0 {
        let y = (resolved.height - resolved.bottom_inset).max(0.0);
        let band = Bounds::from_corners(
            point(bounds.origin.x, bounds.origin.y + px(y * zoom)),
            point(
                bounds.origin.x + bounds.size.width,
                bounds.origin.y + bounds.size.height,
            ),
        );
        window.paint_quad(fill(band, hsla(paint.frame)));
    }

    let paint_rect = |rect: SliceRect, img: Option<Arc<RenderImage>>, window: &mut Window| {
        let Some(img) = img else { return };
        let dst = Bounds::new(
            point(
                bounds.origin.x + px(rect.x * zoom),
                bounds.origin.y + px(rect.y * zoom),
            ),
            size(px(rect.w * zoom), px(rect.h * zoom)),
        );
        let _ = window.paint_image(dst, dst, Corners::default(), img, 0, false);
    };

    match plan_slices(resolved, paint, scale) {
        SlicePlan::Full(rect) => {
            let n_key = |n: Option<Notch>| {
                n.map_or((0, 0), |n| {
                    (
                        (n.width * 2.0).round() as i32,
                        (n.height * 2.0).round() as i32,
                    )
                })
            };
            let key = CacheKey::Full {
                w: (rect.w * 2.0).round() as i32,
                h: (rect.h * 2.0).round() as i32,
                notches: [
                    n_key(resolved.notches.top_left),
                    n_key(resolved.notches.top_right),
                    n_key(resolved.notches.bottom_left),
                    n_key(resolved.notches.bottom_right),
                ],
                radii: rkey,
                paint: pkey,
                scale_milli,
            };
            let img = cached_image(window, Slot::Full, key, || {
                let p = rasterize_region(resolved, paint, rect.x, rect.y, rect.w, rect.h, scale);
                Some((p.width, p.height, p.rgba))
            });
            paint_rect(rect, img, window);
        }
        SlicePlan::NineSlice {
            tl,
            tr,
            bl,
            br,
            top,
            bottom,
            left,
            right,
            reach,
        } => {
            // Paint the 4 corner/notch pieces, keyed ONLY by their own notch
            // dimensions (NOT by the opening's total width/height).
            let corners: [(u8, SliceRect, Option<Notch>); 4] = [
                (0, tl, resolved.notches.top_left),
                (1, tr, resolved.notches.top_right),
                (2, bl, resolved.notches.bottom_left),
                (3, br, resolved.notches.bottom_right),
            ];
            for (which, rect, notch) in corners {
                let (nw, nh) = notch.map_or((0, 0), |n| {
                    (
                        (n.width * 100.0).round() as i32,
                        (n.height * 100.0).round() as i32,
                    )
                });
                let key = CacheKey::Corner {
                    which,
                    notch_w: nw,
                    notch_h: nh,
                    radii: rkey,
                    paint: pkey,
                    scale_milli,
                };
                let img = cached_image(window, Slot::Corner, key, || {
                    let p =
                        rasterize_region(resolved, paint, rect.x, rect.y, rect.w, rect.h, scale);
                    Some((p.width, p.height, p.rgba))
                });
                paint_rect(rect, img, window);
            }

            // Paint the 4 straight edge strips as flat pixel-run quads (never
            // stretched 1px textures, which bleed with atlas borders under
            // linear filtering).
            let device = window.scale_factor();
            let dpx = |n: usize| px(n as f32 / device);
            let paint_h_strip = |rect: SliceRect, window: &mut Window| {
                let mid = rect.x + rect.w * 0.5;
                let col = rasterize_region(resolved, paint, mid, rect.y, 1.0 / scale, reach, scale);
                let x0 = bounds.origin.x + px(rect.x * zoom);
                let x1 = bounds.origin.x + px((rect.x + rect.w) * zoom);
                let y_base = bounds.origin.y + px(rect.y * zoom);
                let rows: &[[u8; 4]] = col.rgba.as_chunks::<4>().0;
                let stride = col.width as usize;
                let mut y = 0usize;
                while y < col.height as usize {
                    let p = rows[y * stride];
                    let mut run = 1usize;
                    while y + run < col.height as usize && rows[(y + run) * stride] == p {
                        run += 1;
                    }
                    if p[3] > 0 {
                        let quad = Bounds::from_corners(
                            point(x0, y_base + dpx(y)),
                            point(x1, y_base + dpx(y + run)),
                        );
                        window.paint_quad(fill(quad, hsla(Rgba(p[0], p[1], p[2], p[3]))));
                    }
                    y += run;
                }
            };
            let paint_v_strip = |rect: SliceRect, window: &mut Window| {
                let mid = rect.y + rect.h * 0.5;
                let row = rasterize_region(resolved, paint, rect.x, mid, reach, 1.0 / scale, scale);
                let x_base = bounds.origin.x + px(rect.x * zoom);
                let y0 = bounds.origin.y + px(rect.y * zoom);
                let y1 = bounds.origin.y + px((rect.y + rect.h) * zoom);
                let cols: &[[u8; 4]] = row.rgba.as_chunks::<4>().0;
                let mut x = 0usize;
                while x < row.width as usize {
                    let p = cols[x];
                    let mut run = 1usize;
                    while x + run < row.width as usize && cols[x + run] == p {
                        run += 1;
                    }
                    if p[3] > 0 {
                        let quad = Bounds::from_corners(
                            point(x_base + dpx(x), y0),
                            point(x_base + dpx(x + run), y1),
                        );
                        window.paint_quad(fill(quad, hsla(Rgba(p[0], p[1], p[2], p[3]))));
                    }
                    x += run;
                }
            };
            if let Some(rect) = top {
                paint_h_strip(rect, window);
            }
            if let Some(rect) = bottom {
                paint_h_strip(rect, window);
            }
            if let Some(rect) = left {
                paint_v_strip(rect, window);
            }
            if let Some(rect) = right {
                paint_v_strip(rect, window);
            }
        }
    }
}

/// The frame's bulge round a split divider's grip, filling the divider's
/// handle. `across`: the divider is horizontal, so the bulge lies on its side.
pub fn grip_bulge(
    cutout: Cutout,
    gutter: f32,
    sides: [bool; 2],
    across: bool,
    zoom: f32,
) -> Option<AnyElement> {
    if !sides.contains(&true) {
        return None;
    }
    let paint = cutout.paint();
    let bulge = GripBulge {
        gutter,
        rise: cutout.grip_rise,
        len: cutout.grip_length,
        shoulder: cutout.grip_length * 0.2,
        sides,
    };
    let layer = canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let device = window.scale_factor();
            let scale = zoom * device;
            let run = if across {
                bounds.size.width
            } else {
                bounds.size.height
            };
            // Too short a divider has no straight edge for the bulge.
            if f32::from(run) / zoom < bulge.len + 4.0 * cutout.notch_height {
                return;
            }
            let hundredths = |v: f32| (v * 100.0).round() as i32;
            let key = CacheKey::Grip {
                bulge: [bulge.gutter, bulge.rise, bulge.len, bulge.shoulder].map(hundredths),
                sides,
                across,
                paint: PaintKey::from(&paint),
                scale_milli: (scale * 1000.0).round() as u32,
            };
            let image = cached_image(window, Slot::Grip, key, || {
                let p = rasterize_grip_bulge(&bulge, &paint, scale);
                let (w, h) = (p.width as usize, p.height as usize);
                if !across {
                    return Some((p.width, p.height, p.rgba));
                }
                // On its side: the first (left) opening is the one above.
                let pixel = |x: usize, y: usize| &p.rgba[(y * w + x) * 4..][..4];
                let turned = (0..w).flat_map(|x| (0..h).flat_map(move |y| pixel(x, y)));
                Some((p.height, p.width, turned.copied().collect()))
            });
            if let Some(image) = image {
                let size = image.size(0).map(|v| px(i32::from(v) as f32 / device));
                // The handle's 1px box starts on the gutter's middle.
                let middle = if across {
                    point(bounds.center().x, bounds.top())
                } else {
                    point(bounds.left(), bounds.center().y)
                };
                let at = Bounds::centered_at(middle, size);
                let at = Bounds::new(snapped(at, device).origin, size);
                let _ = window.paint_image(at, at, Corners::default(), image, 0, false);
            }
        },
    );
    Some(layer.absolute().inset_0().into_any_element())
}

/// Paints the Frame layout's glass tab strip, rising active tab, corner wraps
/// and continuous rim edge line. `build` constructs the [`TabStripShape`] at
/// paint time after tab bounds have been recorded in prepaint.
pub fn tab_strip_layer(
    zoom: f32,
    height: Pixels,
    paint: TabStripPaint,
    build: impl Fn(Bounds<Pixels>, &Window) -> Option<TabStripShape> + 'static,
) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let Some(shape) = build(bounds, window) else {
                return;
            };
            if shape.width <= 1.0 || shape.base <= 1.0 {
                return;
            }
            let scale = zoom * window.scale_factor();
            let scale_milli = (scale * 1000.0).round() as u32;
            let key = CacheKey::TabStrip {
                w: shape.width.round() as i32,
                base: (shape.base * 10.0).round() as i32,
                raise: (shape.tab_raise * 10.0).round() as i32,
                wr: (shape.window_radius * 10.0).round() as i32,
                sr: (shape.surface_radius * 10.0).round() as i32,
                active: shape
                    .active_tab
                    .map(|(l, r)| (l.round() as i32, r.round() as i32)),
                first: shape.first_tab_active,
                tr: (shape.tab_radius * 10.0).round() as i32,
                tf: (shape.tab_fillet * 10.0).round() as i32,
                left_inset: (shape.left_inset * 10.0).round() as i32,
                strip_end: shape.strip_end_x.map(|x| x.round() as i32),
                paint: [paint.frame, paint.strip, paint.edge],
                edge_w: (paint.edge_width * 100.0).round() as i32,
                scale_milli,
            };
            let img = cached_image(window, Slot::TabStrip, key, || {
                let p = rasterize_tab_strip(&shape, &paint, scale);
                Some((p.width, p.height, p.rgba))
            });
            if let Some(img) = img {
                let dst = Bounds::new(
                    bounds.origin,
                    size(px(shape.width * zoom), px(shape.raster_height() * zoom)),
                );
                let _ = window.paint_image(dst, dst, Corners::default(), img, 0, false);
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .right_0()
    .h(height)
    .into_any_element()
}

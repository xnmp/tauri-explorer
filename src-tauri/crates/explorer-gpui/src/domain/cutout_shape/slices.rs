//! Which pieces an opening's overlay is drawn from: corners cached without
//! the opening's size, and stretched edges between them.

use super::{corner_piece_size, OpeningPaint, ResolvedOpening};

/// One piece of a 9-slice decomposition of an opening overlay (in CSS pixels
/// relative to the opening's top-left `(0, y0)`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SliceRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// How an opening overlay is decomposed for cached painting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SlicePlan {
    /// Four independent corner/notch pieces + four 1px straight-edge strips
    /// stretched across the runs between them.
    NineSlice {
        tl: SliceRect,
        tr: SliceRect,
        bl: SliceRect,
        br: SliceRect,
        top: Option<SliceRect>,
        bottom: Option<SliceRect>,
        left: Option<SliceRect>,
        right: Option<SliceRect>,
        reach: f32,
    },
    /// Opening is too small for non-overlapping corner pieces: rasterise whole.
    Full(SliceRect),
}

/// Plans the 9-slice (or full fallback) decomposition for `opening`, in pieces
/// of whole device pixels at `scale` device pixels per CSS pixel.
pub fn plan_slices(opening: &ResolvedOpening, paint: &OpeningPaint, scale: f32) -> SlicePlan {
    let (y0, y1) = opening.opening_y();
    let w = opening.width;
    let h = y1 - y0;
    let whole = |css: f32| (css * scale - 0.01).ceil() / scale;
    let reach = whole(paint.interior_reach().max(2.0));
    let piece = |notch| {
        let (w, h) = corner_piece_size(notch, opening.radii, reach);
        (whole(w), whole(h))
    };
    let (tl_w, tl_h) = piece(opening.notches.top_left);
    let (tr_w, tr_h) = piece(opening.notches.top_right);
    let (bl_w, bl_h) = piece(opening.notches.bottom_left);
    let (br_w, br_h) = piece(opening.notches.bottom_right);

    let top_overlap = tl_w + tr_w > w;
    let bot_overlap = bl_w + br_w > w;
    let left_overlap = tl_h + bl_h > h;
    let right_overlap = tr_h + br_h > h;

    if top_overlap || bot_overlap || left_overlap || right_overlap {
        return SlicePlan::Full(SliceRect {
            x: 0.0,
            y: y0,
            w,
            h,
        });
    }

    let tl = SliceRect {
        x: 0.0,
        y: y0,
        w: tl_w,
        h: tl_h,
    };
    let tr = SliceRect {
        x: w - tr_w,
        y: y0,
        w: tr_w,
        h: tr_h,
    };
    let bl = SliceRect {
        x: 0.0,
        y: y1 - bl_h,
        w: bl_w,
        h: bl_h,
    };
    let br = SliceRect {
        x: w - br_w,
        y: y1 - br_h,
        w: br_w,
        h: br_h,
    };

    let top = (tr.x > tl.w).then_some(SliceRect {
        x: tl.w,
        y: y0,
        w: tr.x - tl.w,
        h: reach,
    });
    let bottom = (br.x > bl.w).then_some(SliceRect {
        x: bl.w,
        y: y1 - reach,
        w: br.x - bl.w,
        h: reach,
    });
    let left = (bl.y > y0 + tl.h).then_some(SliceRect {
        x: 0.0,
        y: y0 + tl.h,
        w: reach,
        h: bl.y - (y0 + tl.h),
    });
    let right = (br.y > y0 + tr.h).then_some(SliceRect {
        x: w - reach,
        y: y0 + tr.h,
        w: reach,
        h: br.y - (y0 + tr.h),
    });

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
    }
}

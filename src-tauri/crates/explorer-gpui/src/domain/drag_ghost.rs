//! The drag image an entry drag carries (USER-3), from the WebView's
//! `createDragGhost` (`use-pointer-drag.svelte.ts`) and the
//! `setDragImage(ghost, 30, 30)` call in `use-item-interactions.svelte.ts`.
//!
//! A single drag shows the entry's picture (thumbnail or icon) over its
//! name; a multi-drag a fanned stack of up to three copies of the picture
//! with an accent count badge over "N items". The whole ghost is
//! translucent so the drop target stays visible. Every length here is in
//! design pixels; the shell scales them by the zoom (`--zoom`).

/// Where the pointer sits on the ghost (`setDragImage(ghost, 30, 30)`).
pub const HOTSPOT: f32 = 30.0;
/// `.pointer-drag-ghost { opacity: 0.6 }`: the whole ghost, stack included.
pub const OPACITY: f32 = 0.6;
/// `padding: 8px`.
pub const PADDING: f32 = 8.0;
/// `gap: 4px` between the picture (or stack) and the label.
pub const GAP: f32 = 4.0;
/// `font-size: 13px`.
pub const FONT: f32 = 13.0;
/// `max-width: 120px` (border box: the label gets 120 less the padding).
pub const MAX_WIDTH: f32 = 120.0;
/// The stack's own box (`width: 44px; height: 40px`); copies overflow it.
pub const STACK_WIDTH: f32 = 44.0;
pub const STACK_HEIGHT: f32 = 40.0;
/// At most this many copies of the picture are fanned.
pub const MAX_LAYERS: usize = 3;
/// The count badge: an 18px pill (`min-width`/`height` 18, radius 9,
/// `padding: 0 4px`), 11px semibold white on the accent, `right: -6px;
/// bottom: -4px` from the stack's box.
pub const BADGE: f32 = 18.0;
pub const BADGE_PAD: f32 = 4.0;
pub const BADGE_FONT: f32 = 11.0;
pub const BADGE_RIGHT: f32 = -6.0;
pub const BADGE_BOTTOM: f32 = -4.0;

/// One copy of the picture in a multi-drag's stack.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layer {
    /// `i` in `createDragGhost`: 0 is the front copy.
    pub index: usize,
    /// Offset of the copy's box from the stack's top-left (`left: 8+5i`,
    /// `top: 8-4i`).
    pub left: f32,
    pub top: f32,
    /// `rotate((i-1)*6deg)`, clockwise, about the copy's centre.
    pub rotate_deg: f32,
    /// `opacity: 1-0.25i`, under the ghost's own [`OPACITY`].
    pub opacity: f32,
}

impl Layer {
    pub fn at(index: usize) -> Self {
        let i = index as f32;
        Self {
            index,
            left: 8.0 + 5.0 * i,
            top: 8.0 - 4.0 * i,
            rotate_deg: (i - 1.0) * 6.0,
            opacity: 1.0 - 0.25 * i,
        }
    }
}

/// What a drag of `count` entries shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    /// The entry's picture over its name.
    Single,
    /// The fanned copies, back to front (the order they paint), and the
    /// badge's text.
    Stack { layers: Vec<Layer>, badge: String },
}

impl Content {
    pub fn of(count: usize) -> Self {
        if count <= 1 {
            return Content::Single;
        }
        let layers = (0..count.min(MAX_LAYERS)).rev().map(Layer::at).collect();
        Content::Stack {
            layers,
            badge: count.to_string(),
        }
    }
}

/// The ghost's text: the entry's name, or "N items" for a multi-drag.
pub fn label(count: usize, name: &str) -> String {
    if count > 1 {
        format!("{count} items")
    } else {
        name.to_string()
    }
}

/// Where the pointer sits on the ghost. The WebView drives in-app drags
/// two ways (`usesPointerDrag` in `platform.ts`): on macOS and Windows a
/// pointer drag centres the ghost on the pointer (`translate(-50%, -50%)`);
/// on Linux an HTML5 drag takes `setDragImage(ghost, 30, 30)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// The pointer on the ghost's ([`HOTSPOT`], [`HOTSPOT`]).
    Hotspot,
    /// The ghost's centre on the pointer.
    Centred,
}

impl Placement {
    /// This platform's rule.
    pub const NATIVE: Placement = if cfg!(any(target_os = "macos", windows)) {
        Placement::Centred
    } else {
        Placement::Hotspot
    };
}

/// A box (relative to the drag source's top-left) the ghost is laid out in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Field {
    /// The ghost's own top-left.
    Corner(f32, f32),
    /// A field centred on the pointer, large enough to hold any ghost
    /// ([`MAX_WIDTH`] wide; [`CENTRE_FIELD_HEIGHT`] tall): the ghost, centred
    /// in it, has its centre on the pointer whatever its size.
    Centred { left: f32, top: f32, w: f32, h: f32 },
}

/// Taller than any ghost: a stack, a 96px picture, a label.
pub const CENTRE_FIELD_HEIGHT: f32 = 400.0;

/// Where the ghost goes, given the pointer's offset inside the drag source
/// when the drag began (GPUI draws the drag view at the source's origin
/// moved with the pointer) and the zoom.
pub fn place(pointer: (f32, f32), zoom: f32, placement: Placement) -> Field {
    match placement {
        Placement::Hotspot => Field::Corner(pointer.0 - HOTSPOT * zoom, pointer.1 - HOTSPOT * zoom),
        Placement::Centred => {
            let (w, h) = (MAX_WIDTH * zoom, CENTRE_FIELD_HEIGHT * zoom);
            Field::Centred {
                left: pointer.0 - w / 2.0,
                top: pointer.1 - h / 2.0,
                w,
                h,
            }
        }
    }
}

/// The box a `w`×`h` picture needs once rotated by `deg` about its centre:
/// a rotated copy is drawn on a canvas this size, centred on the copy's own
/// box, so no corner is clipped.
pub fn rotated_extent(w: f32, h: f32, deg: f32) -> (f32, f32) {
    let (s, c) = deg.to_radians().sin_cos();
    let (s, c) = (s.abs(), c.abs());
    (w * c + h * s, w * s + h * c)
}

/// The label's line box (`line-height: 1.5` on 13px).
pub const LINE: f32 = FONT * 1.5;

/// The widest a label runs: the ghost's `max-width` less its padding.
pub const LABEL_MAX: f32 = MAX_WIDTH - 2.0 * PADDING;

/// One picture box on the OS drag image, turned `rotate_deg` about its
/// centre at `opacity` (under the sheet's own [`OPACITY`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub x: f32,
    pub y: f32,
    pub side: f32,
    pub rotate_deg: f32,
    pub opacity: f32,
}

/// The ghost as one picture, for the OS drag outside the window (AUD-5,
/// USER-3b): the canvas holds every part, the fanned copies' turned corners
/// and the badge's overhang included. Design pixels, origin at the canvas.
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub width: f32,
    pub height: f32,
    /// The pointer's spot: the ghost's [`HOTSPOT`].
    pub hotspot: (f32, f32),
    /// The picture boxes, back to front (the order they paint).
    pub pictures: Vec<Placed>,
    /// The centre of the label's line.
    pub label: (f32, f32),
    /// The badge pill's top-left and width (its height is [`BADGE`]).
    pub badge: Option<(f32, f32, f32)>,
}

/// Lays out the ghost of a drag of `count` entries as the window draws it:
/// `picture` is the picture box's side (`None`: text alone, as a source
/// with no picture drags), `label_width` the fitted label's width and
/// `badge_width` the count's text width.
pub fn sheet(count: usize, picture: Option<f32>, label_width: f32, badge_width: f32) -> Sheet {
    let content = picture.map(|_| Content::of(count));
    let (area_w, area_h) = match (&content, picture) {
        (Some(Content::Stack { .. }), _) => (STACK_WIDTH, STACK_HEIGHT),
        (_, Some(side)) => (side, side),
        _ => (0.0, 0.0),
    };
    let label_w = label_width.clamp(0.0, LABEL_MAX);
    let ghost_w = (area_w.max(label_w) + 2.0 * PADDING).min(MAX_WIDTH);
    let gap = if area_h > 0.0 { GAP } else { 0.0 };
    let ghost_h = PADDING + area_h + gap + LINE + PADDING;
    // `align-items: center`: a picture wider than the box overflows both
    // sides evenly.
    let (ax, ay) = ((ghost_w - area_w) / 2.0, PADDING);
    let side = picture.unwrap_or(0.0);
    let (pictures, badge) = match content {
        Some(Content::Single) => (
            vec![Placed {
                x: ax,
                y: ay,
                side,
                rotate_deg: 0.0,
                opacity: 1.0,
            }],
            None,
        ),
        Some(Content::Stack { layers, .. }) => {
            let copies = layers
                .iter()
                .map(|l| Placed {
                    x: ax + l.left,
                    y: ay + l.top,
                    side,
                    rotate_deg: l.rotate_deg,
                    opacity: l.opacity,
                })
                .collect();
            let w = BADGE.max(badge_width.max(0.0) + 2.0 * BADGE_PAD);
            let badge = (
                ax + STACK_WIDTH - BADGE_RIGHT - w,
                ay + STACK_HEIGHT - BADGE_BOTTOM - BADGE,
                w,
            );
            (copies, Some(badge))
        }
        None => (Vec::new(), None),
    };
    let label = (ghost_w / 2.0, ay + area_h + gap + LINE / 2.0);
    // The canvas: the ghost's box and everything drawn past it.
    let (mut x0, mut y0, mut x1, mut y1) = (0.0f32, 0.0f32, ghost_w, ghost_h);
    for p in &pictures {
        let (w, h) = rotated_extent(p.side, p.side, p.rotate_deg);
        let (cx, cy) = (p.x + p.side / 2.0, p.y + p.side / 2.0);
        x0 = x0.min(cx - w / 2.0);
        y0 = y0.min(cy - h / 2.0);
        x1 = x1.max(cx + w / 2.0);
        y1 = y1.max(cy + h / 2.0);
    }
    if let Some((bx, by, bw)) = badge {
        x0 = x0.min(bx);
        y0 = y0.min(by);
        x1 = x1.max(bx + bw);
        y1 = y1.max(by + BADGE);
    }
    let (dx, dy) = (-x0.floor(), -y0.floor());
    Sheet {
        width: (x1 + dx).ceil(),
        height: (y1 + dy).ceil(),
        hotspot: (HOTSPOT + dx, HOTSPOT + dy),
        pictures: pictures
            .into_iter()
            .map(|p| Placed {
                x: p.x + dx,
                y: p.y + dy,
                ..p
            })
            .collect(),
        label: (label.0 + dx, label.1 + dy),
        badge: badge.map(|(x, y, w)| (x + dx, y + dy, w)),
    }
}

/// `text` cut to fit `max` (`text-overflow: ellipsis`): the longest prefix
/// that fits with "…" after it, as `measure` reads widths.
pub fn fit_label(text: &str, max: f32, measure: impl Fn(&str) -> f32) -> String {
    if measure(text) <= max {
        return text.to_string();
    }
    let ends: Vec<usize> = text.char_indices().map(|(i, _)| i).skip(1).collect();
    let (mut lo, mut hi) = (0usize, ends.len());
    let cut = |n: usize| match n {
        0 => "\u{2026}".to_string(),
        n => format!("{}\u{2026}", &text[..ends[n - 1]]),
    };
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if measure(&cut(mid)) <= max {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    cut(lo)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_sheet_is_the_ghost_with_the_hotspot_on_it() {
        let s = sheet(1, Some(22.0), 50.0, 0.0);
        // 8 + 50 + 8 wide; 8 + 22 + 4 + 19.5 + 8 tall.
        assert_eq!((s.width, s.height), (66.0, 62.0));
        assert_eq!(s.hotspot, (HOTSPOT, HOTSPOT));
        assert_eq!(
            s.pictures,
            [Placed {
                x: 22.0,
                y: 8.0,
                side: 22.0,
                rotate_deg: 0.0,
                opacity: 1.0
            }]
        );
        assert_eq!(s.label, (33.0, 8.0 + 22.0 + 4.0 + LINE / 2.0));
        assert_eq!(s.badge, None);
    }

    #[test]
    fn a_long_label_is_held_to_the_max_width() {
        let s = sheet(1, Some(22.0), 500.0, 0.0);
        assert_eq!(s.width, MAX_WIDTH);
    }

    #[test]
    fn a_text_only_sheet_has_no_picture_and_no_gap() {
        let s = sheet(3, None, 40.0, 7.0);
        assert!(s.pictures.is_empty() && s.badge.is_none());
        assert_eq!(s.height, (2.0 * PADDING + LINE).ceil());
        assert_eq!(s.label.1, PADDING + LINE / 2.0);
    }

    #[test]
    fn a_stack_sheet_holds_every_turned_corner_and_the_badge() {
        let s = sheet(5, Some(48.0), 40.0, 7.0);
        assert_eq!(s.pictures.len(), MAX_LAYERS);
        for p in &s.pictures {
            let (w, h) = rotated_extent(p.side, p.side, p.rotate_deg);
            let (cx, cy) = (p.x + p.side / 2.0, p.y + p.side / 2.0);
            assert!(cx - w / 2.0 >= 0.0 && cy - h / 2.0 >= 0.0, "{p:?}");
            assert!(cx + w / 2.0 <= s.width && cy + h / 2.0 <= s.height, "{p:?}");
        }
        let (bx, by, bw) = s.badge.expect("a badge");
        assert!(bx >= 0.0 && by >= 0.0 && bx + bw <= s.width && by + BADGE <= s.height);
        // The pill wraps its text: 7 + 2 * 4 is under the 18px minimum.
        assert_eq!(bw, BADGE);
        // The back copy runs past the ghost's right edge: the canvas grows.
        assert!(s.width > STACK_WIDTH + 2.0 * PADDING, "{}", s.width);
        assert_eq!(s.hotspot, (HOTSPOT, HOTSPOT));
        // Back copy first: the front copy (index 0, turned -6°) paints last.
        assert_eq!(s.pictures.last().map(|p| p.rotate_deg), Some(-6.0));
    }

    #[test]
    fn a_wide_badge_grows_left_from_the_overhang() {
        let right = |s: &Sheet| {
            let (x, _, w) = s.badge.unwrap();
            x + w - s.label.0
        };
        let narrow = sheet(5, Some(48.0), 40.0, 7.0);
        let wide = sheet(usize::MAX, Some(48.0), 40.0, 120.0);
        assert_eq!(wide.badge.unwrap().2, 128.0);
        assert!((right(&narrow) - right(&wide)).abs() < 1e-4);
        // It ran past the ghost's left edge, so the canvas grew left and the
        // hotspot moved with it.
        assert!(wide.badge.unwrap().0 >= 0.0);
        assert!(wide.hotspot.0 > HOTSPOT);
    }

    #[test]
    fn a_picture_wider_than_the_ghost_overflows_both_sides() {
        let s = sheet(1, Some(128.0), 20.0, 0.0);
        // The ghost holds 120; the picture overflows 4px each side, so the
        // canvas starts 4px left of the ghost and the hotspot is 4px in.
        assert_eq!(s.pictures[0].x, 0.0);
        assert_eq!(s.width, 128.0);
        assert_eq!(s.hotspot, (HOTSPOT + 4.0, HOTSPOT));
        assert_eq!(s.label.0, 64.0);
    }

    /// One unit per char: a measure the cuts can be checked against.
    fn chars(s: &str) -> f32 {
        s.chars().count() as f32
    }

    #[test]
    fn a_label_that_fits_is_kept_whole() {
        assert_eq!(fit_label("notes.md", 8.0, chars), "notes.md");
        assert_eq!(fit_label("", 0.0, chars), "");
    }

    #[test]
    fn a_long_label_keeps_the_longest_prefix_with_an_ellipsis() {
        assert_eq!(fit_label("abcdefghij", 5.0, chars), "abcd\u{2026}");
        // Multi-byte names are cut on a character boundary.
        assert_eq!(fit_label("日本語のファイル", 4.0, chars), "日本語\u{2026}");
        // Too narrow for any of it: the ellipsis alone.
        assert_eq!(fit_label("abc", 0.5, chars), "\u{2026}");
    }

    #[test]
    fn a_single_drag_shows_the_picture_and_the_name() {
        assert_eq!(Content::of(1), Content::Single);
        assert_eq!(label(1, "notes.md"), "notes.md");
    }

    #[test]
    fn a_zero_count_is_treated_as_a_single_drag() {
        assert_eq!(Content::of(0), Content::Single);
    }

    #[test]
    fn a_five_item_drag_fans_three_copies_back_to_front() {
        let Content::Stack { layers, badge } = Content::of(5) else {
            panic!("a stack");
        };
        assert_eq!(badge, "5");
        assert_eq!(label(5, "ignored"), "5 items");
        let expect = [
            Layer {
                index: 2,
                left: 18.0,
                top: 0.0,
                rotate_deg: 6.0,
                opacity: 0.5,
            },
            Layer {
                index: 1,
                left: 13.0,
                top: 4.0,
                rotate_deg: 0.0,
                opacity: 0.75,
            },
            Layer {
                index: 0,
                left: 8.0,
                top: 8.0,
                rotate_deg: -6.0,
                opacity: 1.0,
            },
        ];
        assert_eq!(layers, expect);
    }

    #[test]
    fn a_two_item_drag_fans_two_copies() {
        let Content::Stack { layers, .. } = Content::of(2) else {
            panic!("a stack");
        };
        let order: Vec<_> = layers.iter().map(|l| l.index).collect();
        assert_eq!(order, [1, 0]);
    }

    #[test]
    fn a_huge_count_still_fans_three_and_badges_the_count() {
        let Content::Stack { layers, badge } = Content::of(usize::MAX) else {
            panic!("a stack");
        };
        assert_eq!(layers.len(), MAX_LAYERS);
        assert_eq!(badge, usize::MAX.to_string());
    }

    #[test]
    fn the_pointer_lands_on_the_hotspot_at_any_zoom() {
        let at = |zoom| place((50.0, 12.0), zoom, Placement::Hotspot);
        assert_eq!(at(1.0), Field::Corner(20.0, -18.0));
        assert_eq!(at(1.5), Field::Corner(5.0, -33.0));
    }

    #[test]
    fn a_centred_field_has_the_pointer_at_its_centre_at_any_zoom() {
        for zoom in [1.0, 1.5, 0.5] {
            let Field::Centred { left, top, w, h } = place((50.0, 12.0), zoom, Placement::Centred)
            else {
                panic!("a centred field");
            };
            assert_eq!((left + w / 2.0, top + h / 2.0), (50.0, 12.0));
            assert_eq!((w, h), (MAX_WIDTH * zoom, CENTRE_FIELD_HEIGHT * zoom));
        }
    }

    #[test]
    fn a_rotated_extent_holds_the_rotated_corners() {
        assert_eq!(rotated_extent(48.0, 48.0, 0.0), (48.0, 48.0));
        let (w, h) = rotated_extent(48.0, 48.0, 6.0);
        // A 48px square turned 6°: 48(cos 6° + sin 6°).
        assert!((w - 52.755).abs() < 0.01 && (h - w).abs() < 1e-4, "{w}x{h}");
        assert_eq!(rotated_extent(48.0, 48.0, -6.0), (w, h));
    }
}

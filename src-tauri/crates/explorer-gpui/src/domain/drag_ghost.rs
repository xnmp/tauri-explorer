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

#[cfg(test)]
mod tests {
    use super::*;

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

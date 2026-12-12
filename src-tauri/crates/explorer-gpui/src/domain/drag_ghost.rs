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

/// Where the ghost's top-left sits relative to the drag source's top-left,
/// given the pointer's offset inside the source when the drag began: the
/// pointer lands on the [`HOTSPOT`] (scaled by `zoom`) of the ghost.
pub fn origin_in_source(pointer: (f32, f32), zoom: f32) -> (f32, f32) {
    (pointer.0 - HOTSPOT * zoom, pointer.1 - HOTSPOT * zoom)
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
        assert_eq!(origin_in_source((50.0, 12.0), 1.0), (20.0, -18.0));
        assert_eq!(origin_in_source((50.0, 12.0), 1.5), (5.0, -33.0));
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

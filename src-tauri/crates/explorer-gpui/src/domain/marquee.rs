//! Marquee (rubber-band) selection: the drag's band and what it covers
//! (`use-marquee-selection.svelte.ts`).
//!
//! Coordinates are window pixels, the space GPUI paints and reports the
//! pointer in. The band is anchored to the listing container, not to its
//! content: scrolling under a held band changes what it covers, not where
//! it is (#756). Hit testing runs against the rectangles the entries were
//! last painted at, each clipped to the scrollers it sits in (the list, a
//! List card, a Tiles panel), so it follows the real layout of every view
//! instead of recomputing it (A:138), at any zoom (A:058).

/// An axis-aligned rectangle in window pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Rect {
    pub fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn width(&self) -> f32 {
        self.right - self.left
    }

    pub fn height(&self) -> f32 {
        self.bottom - self.top
    }

    /// No area: a band that has not left its anchor along an axis.
    pub fn is_empty(&self) -> bool {
        !(self.width() > 0.0 && self.height() > 0.0)
    }

    /// The overlap of two rectangles, or `None` when they only touch.
    pub fn intersect(&self, other: &Rect) -> Option<Rect> {
        let r = Rect::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        );
        (!r.is_empty()).then_some(r)
    }

    /// The smallest rectangle round both.
    pub fn union(&self, other: &Rect) -> Rect {
        Rect::new(
            self.left.min(other.left),
            self.top.min(other.top),
            self.right.max(other.right),
            self.bottom.max(other.bottom),
        )
    }

    pub fn contains(&self, (x, y): (f32, f32)) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }
}

/// An entry as it was painted: its bounds and the visible area of the
/// scrollers around it (GPUI's content mask).
#[derive(Debug, Clone, PartialEq)]
pub struct HitItem {
    pub path: String,
    pub bounds: Rect,
    pub clip: Rect,
}

/// What a pointer move means for a held marquee.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveOutcome {
    /// The band follows the pointer.
    Tracked,
    /// The button is no longer held: the release was missed (it happened
    /// outside the window, or something swallowed it). The drag ends
    /// without applying this move (`buttons === 0`, f88faddeb).
    Abandoned,
}

/// A marquee drag in progress.
#[derive(Debug, Clone, PartialEq)]
pub struct Marquee {
    container: Rect,
    /// The band never rises above this (the Details header's bottom; the
    /// container's top in List and Tiles, which have no boundary: 4422cd756).
    floor: f32,
    anchor: (f32, f32),
    pointer: (f32, f32),
    additive: bool,
    /// The paths last applied, so an unchanged band changes nothing.
    last: Option<Vec<String>>,
}

impl Marquee {
    /// Starts a drag at `press`, or `None` when the press is outside the
    /// container or above its floor (on the Details header). `additive`
    /// (Ctrl or Cmd held) adds what the band covers to the selection
    /// instead of replacing it.
    pub fn begin(press: (f32, f32), container: Rect, floor: f32, additive: bool) -> Option<Self> {
        let floor = floor.clamp(container.top, container.bottom);
        if !container.contains(press) || press.1 < floor {
            return None;
        }
        Some(Self {
            container,
            floor,
            anchor: press,
            pointer: press,
            additive,
            last: None,
        })
    }

    /// Follows the pointer, clamped to the container below its floor so the
    /// band never overflows the list (de9fc6c0d).
    pub fn drag_to(&mut self, pointer: (f32, f32), button_held: bool) -> MoveOutcome {
        if !button_held {
            return MoveOutcome::Abandoned;
        }
        self.pointer = (
            pointer.0.clamp(self.container.left, self.container.right),
            pointer.1.clamp(self.floor, self.container.bottom),
        );
        MoveOutcome::Tracked
    }

    pub fn band(&self) -> Rect {
        let (a, p) = (self.anchor, self.pointer);
        Rect::new(a.0.min(p.0), a.1.min(p.1), a.0.max(p.0), a.1.max(p.1))
    }

    pub fn additive(&self) -> bool {
        self.additive
    }

    /// The listed paths the band covers, in paint order, or `None` when
    /// they are the ones last returned (a move within the same rows).
    pub fn take_hits(&mut self, items: &[HitItem]) -> Option<Vec<String>> {
        let hits = covered(&self.band(), items);
        if self.last.as_ref() == Some(&hits) {
            return None;
        }
        self.last = Some(hits.clone());
        Some(hits)
    }
}

/// The items whose visible part strictly overlaps `band`: an edge that only
/// touches does not count (#756), a zero-area band covers nothing, and the
/// part of an item scrolled out of its scroller cannot be hit (#1240).
pub fn covered(band: &Rect, items: &[HitItem]) -> Vec<String> {
    if band.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for item in items {
        let hit = item
            .bounds
            .intersect(&item.clip)
            .is_some_and(|visible| visible.intersect(band).is_some());
        if hit && !out.contains(&item.path) {
            out.push(item.path.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str, top: f32) -> HitItem {
        HitItem {
            path: path.into(),
            bounds: Rect::new(0.0, top, 100.0, top + 32.0),
            clip: Rect::new(0.0, 0.0, 1000.0, 1000.0),
        }
    }

    const CONTAINER: Rect = Rect {
        left: 0.0,
        top: 0.0,
        right: 400.0,
        bottom: 300.0,
    };

    #[test]
    fn a_press_outside_the_container_or_on_the_header_starts_nothing() {
        assert!(Marquee::begin((500.0, 10.0), CONTAINER, 0.0, false).is_none());
        assert!(Marquee::begin((10.0, 20.0), CONTAINER, 32.0, false).is_none());
        assert!(Marquee::begin((10.0, 40.0), CONTAINER, 32.0, false).is_some());
    }

    #[test]
    fn the_band_spans_anchor_and_pointer_in_any_direction() {
        let mut m = Marquee::begin((200.0, 200.0), CONTAINER, 0.0, false).unwrap();
        assert!(m.band().is_empty(), "a press alone has no area");
        m.drag_to((50.0, 120.0), true);
        assert_eq!(m.band(), Rect::new(50.0, 120.0, 200.0, 200.0));
        m.drag_to((300.0, 250.0), true);
        assert_eq!(m.band(), Rect::new(200.0, 200.0, 300.0, 250.0));
    }

    #[test]
    fn the_band_is_clamped_to_the_container_below_its_floor() {
        let mut m = Marquee::begin((100.0, 100.0), CONTAINER, 32.0, false).unwrap();
        m.drag_to((-50.0, -50.0), true);
        assert_eq!(m.band(), Rect::new(0.0, 32.0, 100.0, 100.0));
        m.drag_to((900.0, 900.0), true);
        assert_eq!(m.band(), Rect::new(100.0, 100.0, 400.0, 300.0));
    }

    #[test]
    fn a_move_without_the_button_abandons_and_does_not_move_the_band() {
        let mut m = Marquee::begin((10.0, 10.0), CONTAINER, 0.0, false).unwrap();
        m.drag_to((80.0, 80.0), true);
        assert_eq!(m.drag_to((300.0, 300.0), false), MoveOutcome::Abandoned);
        assert_eq!(m.band(), Rect::new(10.0, 10.0, 80.0, 80.0));
    }

    #[test]
    fn edges_that_only_touch_do_not_count() {
        let items = [item("a", 0.0), item("b", 32.0), item("c", 64.0)];
        // Bottom edge exactly on b's top: only a.
        assert_eq!(covered(&Rect::new(10.0, 5.0, 20.0, 32.0), &items), ["a"]);
        // One pixel into b.
        assert_eq!(
            covered(&Rect::new(10.0, 5.0, 20.0, 33.0), &items),
            ["a", "b"]
        );
        // Right of every item.
        assert!(covered(&Rect::new(100.0, 0.0, 200.0, 90.0), &items).is_empty());
    }

    #[test]
    fn a_zero_area_band_covers_nothing() {
        let items = [item("a", 0.0)];
        assert!(covered(&Rect::new(10.0, 5.0, 10.0, 30.0), &items).is_empty());
        assert!(covered(&Rect::new(10.0, 5.0, 50.0, 5.0), &items).is_empty());
    }

    #[test]
    fn the_part_of_an_item_outside_its_scroller_cannot_be_hit() {
        // A card row half scrolled out of its card (clip ends at y=48).
        let row = HitItem {
            path: "inner".into(),
            bounds: Rect::new(0.0, 40.0, 100.0, 72.0),
            clip: Rect::new(0.0, 0.0, 100.0, 48.0),
        };
        assert!(covered(
            &Rect::new(0.0, 50.0, 50.0, 70.0),
            std::slice::from_ref(&row)
        )
        .is_empty());
        assert_eq!(
            covered(
                &Rect::new(0.0, 45.0, 50.0, 70.0),
                std::slice::from_ref(&row)
            ),
            ["inner"]
        );
        // Wholly clipped away.
        let hidden = HitItem {
            clip: Rect::new(0.0, 0.0, 100.0, 40.0),
            ..row
        };
        assert!(covered(&Rect::new(0.0, 0.0, 100.0, 100.0), &[hidden]).is_empty());
    }

    #[test]
    fn take_hits_reports_only_changes() {
        let items = [item("a", 0.0), item("b", 32.0)];
        let mut m = Marquee::begin((50.0, 5.0), CONTAINER, 0.0, false).unwrap();
        m.drag_to((60.0, 10.0), true);
        assert_eq!(m.take_hits(&items), Some(vec!["a".to_string()]));
        m.drag_to((70.0, 20.0), true);
        assert_eq!(m.take_hits(&items), None, "still only a");
        m.drag_to((70.0, 40.0), true);
        assert_eq!(m.take_hits(&items), Some(vec!["a".into(), "b".into()]));
    }

    #[test]
    fn a_path_painted_twice_is_reported_once() {
        let items = [item("a", 0.0), item("a", 32.0)];
        assert_eq!(covered(&Rect::new(0.0, 0.0, 50.0, 60.0), &items), ["a"]);
    }
}

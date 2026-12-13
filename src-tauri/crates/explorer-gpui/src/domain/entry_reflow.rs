//! A split source's entries gliding to their reflowed places (#1718,
//! `domain/entry-reflow.ts`, `state/entry-reflow-motion.ts`): when a split
//! narrows (or shortens) a Tiles grid or a List column flow, the view lays
//! out at its new size on the first frame and each entry glides from where
//! it was painted to its new place, keyed by path (a reflow rechunks rows,
//! so position in the list is no key). Pure: the pane measures and paints.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// `PANE_CREATION_MS`: the split's reveal, which the glide shares.
pub const GLIDE: Duration = Duration::from_millis(220);

/// `PANE_CREATION_EASING`: `cubic-bezier(0.33, 1, 0.68, 1)`.
pub fn easing(t: f32) -> f32 {
    crate::domain::easing::cubic_bezier(0.33, 1.0, 0.68, 1.0, t)
}

/// Entries' painted top-left corners by path, in design px.
pub type Positions = HashMap<String, (f32, f32)>;

/// Sub-pixel offsets are layout noise, not motion.
const STILL_PX: f32 = 0.5;

/// A running glide: entries painted at `from` when it began, drawn from
/// there toward their places now (`to`, which follows the layout every
/// frame, so a split that settles its size over two frames still lands
/// each entry exactly), arriving after [`GLIDE`].
#[derive(Debug, Clone, PartialEq)]
pub struct Glide {
    start: Instant,
    from: Positions,
    to: Positions,
}

impl Glide {
    /// A glide from the places entries were painted at `start`.
    pub fn new(from: Positions, start: Instant) -> Self {
        Self {
            start,
            from,
            to: Positions::new(),
        }
    }

    /// The entries' places in this frame's layout.
    pub fn follow(&mut self, to: Positions) {
        self.to = to;
    }

    /// How far `key` is drawn from its place at `now` (`planEntryReflow`):
    /// a newly shown entry is in place (fading it in would blank the first
    /// frame), and so is a still, sub-pixel or non-finite one.
    pub fn offset(&self, key: &str, now: Instant) -> (f32, f32) {
        let (Some(from), Some(to)) = (self.from.get(key), self.to.get(key)) else {
            return (0.0, 0.0);
        };
        let (dx, dy) = (from.0 - to.0, from.1 - to.1);
        if !dx.is_finite() || !dy.is_finite() || (dx.abs() < STILL_PX && dy.abs() < STILL_PX) {
            return (0.0, 0.0);
        }
        let left = 1.0 - easing(self.progress(now));
        (dx * left, dy * left)
    }

    fn progress(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.start).as_secs_f32() / GLIDE.as_secs_f32()
    }

    /// Whether it is still moving at `now`.
    pub fn running(&self, now: Instant) -> bool {
        self.progress(now) < 1.0
    }

    /// `at` (entries' places) as painted at `now`: where a glide that
    /// interrupts this one starts from.
    pub fn painted(&self, at: &Positions, now: Instant) -> Positions {
        at.iter()
            .map(|(key, (x, y))| {
                let (dx, dy) = self.offset(key, now);
                (key.clone(), (x + dx, y + dy))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(entries: &[(&str, f32, f32)]) -> Positions {
        entries
            .iter()
            .map(|(k, x, y)| (k.to_string(), (*x, *y)))
            .collect()
    }

    fn glide(from: &[(&str, f32, f32)], to: &[(&str, f32, f32)], start: Instant) -> Glide {
        let mut g = Glide::new(at(from), start);
        g.follow(at(to));
        g
    }

    #[test]
    fn moved_entries_glide_from_where_they_were_painted_to_their_place() {
        let t0 = Instant::now();
        let before = [
            ("a", 0.0, 0.0),
            ("b", 100.0, 0.0),
            ("c", 200.0, 0.0),
            ("d", 300.0, 0.3),
        ];
        let after = [
            ("a", 0.0, 0.0),
            ("b", 100.0, 0.0),
            ("c", 0.0, 120.0),
            ("d", 300.0, 0.0),
            ("new", 50.0, 50.0),
        ];
        let g = glide(&before, &after, t0);
        // The first frame paints c where it was; still, sub-pixel and new
        // entries are in place.
        assert_eq!(g.offset("c", t0), (200.0, -120.0));
        for key in ["a", "b", "d", "new", "absent"] {
            assert_eq!(g.offset(key, t0), (0.0, 0.0), "{key}");
        }
        // Part way it lies between, past the halfway mark early (an
        // ease-out), and ends exactly in place.
        let (dx, dy) = g.offset("c", t0 + GLIDE / 4);
        assert!(
            dx > 0.0 && dx < 100.0 && dy < 0.0 && dy > -60.0,
            "{dx} {dy}"
        );
        assert!(g.running(t0 + GLIDE / 2));
        assert_eq!(g.offset("c", t0 + GLIDE), (0.0, 0.0));
        assert!(!g.running(t0 + GLIDE));
        assert_eq!(g.offset("c", t0 + GLIDE * 3), (0.0, 0.0));
    }

    /// The split's layout settles a frame late: the glide follows it, so
    /// the entry still starts where it was and lands in its final place.
    #[test]
    fn a_layout_that_settles_late_is_followed_to_the_exact_end() {
        let t0 = Instant::now();
        let mut g = glide(&[("c", 200.0, 0.0)], &[("c", 0.0, 120.0)], t0);
        g.follow(at(&[("c", 0.0, 110.0)]));
        assert_eq!(g.painted(&at(&[("c", 0.0, 110.0)]), t0)["c"], (200.0, 0.0));
        assert_eq!(
            g.painted(&at(&[("c", 0.0, 110.0)]), t0 + GLIDE)["c"],
            (0.0, 110.0)
        );
    }

    #[test]
    fn an_interrupting_glide_starts_from_the_painted_positions() {
        let t0 = Instant::now();
        let first = glide(&[("c", 200.0, 0.0)], &[("c", 0.0, 120.0)], t0);
        let mid = t0 + GLIDE / 2;
        let painted = first.painted(&at(&[("c", 0.0, 120.0)]), mid);
        let (x, y) = painted["c"];
        assert!(
            x > 0.0 && x < 200.0 && y > 0.0 && y < 120.0,
            "between: {x} {y}"
        );
        let mut second = Glide::new(painted, mid);
        second.follow(at(&[("c", 0.0, 240.0)]));
        assert_eq!(second.offset("c", mid), (x, y - 240.0), "no jump");
    }

    #[test]
    fn malformed_positions_do_not_move() {
        let t0 = Instant::now();
        for from in [f32::NAN, f32::INFINITY] {
            let g = glide(&[("a", from, 0.0)], &[("a", 1.0, 2.0)], t0);
            assert_eq!(g.offset("a", t0), (0.0, 0.0));
        }
        let none = glide(&[], &[("a", 1.0, 2.0)], t0);
        assert_eq!(none.offset("a", t0), (0.0, 0.0));
    }
}

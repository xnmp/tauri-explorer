//! Pointer intent for keyboard-driven pickers (`composables/
//! use-pointer-intent.svelte.ts`, scar `A:072`, `b3d087495`, `55913e428`,
//! `9482140ed`): the palette and Quick Open select the row under the
//! pointer only after a deliberate move. A pointer resting where the picker
//! opened, a row scrolled or re-ranked under a still pointer, and a corded
//! mouse's drift of a pixel or two never take the highlight from the
//! keyboard.
//!
//! - [`PointerIntent::armed`]: the picker opened; moves in the first
//!   [`GRACE`] are ignored (the pointer is wherever it happened to be).
//! - [`PointerIntent::reset`]: keyboard navigation or new results; the
//!   pointer's last position becomes the anchor again.
//! - [`PointerIntent::track`]: a pointer position, in design px (CSS px:
//!   window px over the zoom); past [`THRESHOLD`] from the anchor it is a
//!   real move until the next reset.

use std::time::{Duration, Instant};

/// `usePointerIntent(thresholdPx = 6)`.
pub const THRESHOLD: f32 = 6.0;
/// `arm(graceMs = 150)`.
pub const GRACE: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerIntent {
    ready_at: Instant,
    anchor: Option<(f32, f32)>,
    last: Option<(f32, f32)>,
    moved: bool,
}

impl PointerIntent {
    /// `arm()`, at `now`.
    pub fn armed(now: Instant) -> Self {
        Self {
            ready_at: now + GRACE,
            anchor: None,
            last: None,
            moved: false,
        }
    }

    /// Whether the pointer has moved deliberately since the last reset.
    pub fn moved(&self) -> bool {
        self.moved
    }

    /// `reset()`: re-anchor at the last position, so nearby drift cannot
    /// take the selection the keyboard just set.
    pub fn reset(&mut self) {
        self.moved = false;
        self.anchor = self.last;
    }

    /// `track(x, y)`: feeds a position; flips [`Self::moved`] once it
    /// leaves the dead zone round the anchor.
    pub fn track(&mut self, at: (f32, f32), now: Instant) {
        if now < self.ready_at {
            return;
        }
        let anchor = *self.anchor.get_or_insert(at);
        if !self.moved {
            let (dx, dy) = (at.0 - anchor.0, at.1 - anchor.1);
            if dx * dx + dy * dy > THRESHOLD * THRESHOLD {
                self.moved = true;
            }
        }
        self.last = Some(at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> (PointerIntent, Instant) {
        let t0 = Instant::now();
        (PointerIntent::armed(t0), t0 + GRACE)
    }

    /// `tests/composables/use-pointer-intent.test.ts`, case by case.
    #[test]
    fn ignores_movement_during_the_grace_period() {
        let t0 = Instant::now();
        let mut p = PointerIntent::armed(t0);
        p.track((100., 100.), t0);
        p.track((200., 200.), t0 + Duration::from_millis(149));
        assert!(!p.moved());
    }

    #[test]
    fn ignores_drift_within_the_dead_zone_once_ready() {
        let (mut p, now) = ready();
        p.track((100., 100.), now);
        p.track((103., 101.), now);
        p.track((98., 102.), now);
        assert!(!p.moved());
        // Exactly 6px is still drift (`>` not `>=`).
        p.track((106., 100.), now);
        assert!(!p.moved());
    }

    #[test]
    fn flips_on_a_deliberate_move_past_the_threshold() {
        let (mut p, now) = ready();
        p.track((100., 100.), now);
        p.track((110., 100.), now);
        assert!(p.moved());
    }

    #[test]
    fn reset_reanchors_so_drift_after_keyboard_nav_is_ignored() {
        let (mut p, now) = ready();
        p.track((100., 100.), now);
        p.track((120., 100.), now);
        assert!(p.moved());
        p.reset();
        assert!(!p.moved());
        p.track((122., 100.), now);
        assert!(!p.moved());
        p.track((132., 100.), now);
        assert!(p.moved());
    }

    /// A move during the grace period anchors nothing: the first position
    /// after it is the anchor.
    #[test]
    fn the_anchor_is_the_first_position_after_the_grace_period() {
        let t0 = Instant::now();
        let mut p = PointerIntent::armed(t0);
        p.track((0., 0.), t0);
        p.track((100., 100.), t0 + GRACE);
        p.track((103., 100.), t0 + GRACE);
        assert!(!p.moved());
    }

    /// A reset before any tracked position leaves no anchor: the next
    /// position anchors.
    #[test]
    fn a_reset_with_no_position_yet_anchors_at_the_next_one() {
        let (mut p, now) = ready();
        p.reset();
        p.track((50., 50.), now);
        assert!(!p.moved());
        p.track((60., 50.), now);
        assert!(p.moved());
    }
}

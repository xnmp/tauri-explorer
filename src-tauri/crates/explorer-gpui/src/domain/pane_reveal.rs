//! A split's anchored reveal (RN-11, `state/pane-creation-motion.ts`,
//! `domain/pane-motion.ts`): the source pane's frame is held at the size
//! it had before the split, covering the new pane, and its far edge moves
//! back to its new place over the split's 220ms; the divider travels with
//! that edge and the new pane is uncovered from the divider's side, its
//! content still at its final place. Both panes' entries are in their
//! places from the first frame. Pure: the workspace paints it.

use std::time::{Duration, Instant};

/// `PANE_CREATION_MS`.
pub const REVEAL: Duration = Duration::from_millis(220);

/// `PANE_CREATION_EASING`: `cubic-bezier(0.33, 1, 0.68, 1)`.
pub(super) fn easing(t: f32) -> f32 {
    super::easing::cubic_bezier(0.33, 1.0, 0.68, 1.0, t)
}

/// The reveal of `pane`, split off `source`. Its clock starts on the first
/// frame that draws the split.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reveal {
    pub source: u64,
    pub pane: u64,
    /// Run backwards (USER-7, beyond the WebView, which closes at once):
    /// `pane` is closing and `source`, its sibling, grows back over it.
    pub closing: bool,
    start: Option<Instant>,
}

impl Reveal {
    pub fn new(source: u64, pane: u64) -> Self {
        Self {
            source,
            pane,
            closing: false,
            start: None,
        }
    }

    /// `pane` closing into `survivor`: the opening run backwards, the
    /// survivor's frame growing from its edge over the closing pane.
    pub fn closing(survivor: u64, pane: u64) -> Self {
        Self {
            closing: true,
            ..Self::new(survivor, pane)
        }
    }

    /// The eased share of `pane` uncovered at `now` (0 to 1), starting the
    /// clock if this is its first frame: rising as a split opens, falling
    /// as a pane closes.
    pub fn eased(&mut self, now: Instant) -> f32 {
        let start = *self.start.get_or_insert(now);
        let t = now.saturating_duration_since(start).as_secs_f32() / REVEAL.as_secs_f32();
        let done = easing(t.clamp(0.0, 1.0));
        if self.closing {
            1.0 - done
        } else {
            done
        }
    }

    /// Whether it still moves at `now`: true until its clock has run.
    pub fn running(&self, now: Instant) -> bool {
        self.start
            .is_none_or(|start| now.saturating_duration_since(start) < REVEAL)
    }
}

/// How much of the new pane, `extent` long and `gap` past the source's
/// final edge, the held source frame still covers from the divider's side
/// when `eased` of the way: all of it and the gap at the start (the source
/// frame spans what it spanned before the split), none at the end
/// (`clipPath` from `inset(amount)` to `inset(0)`).
pub fn covered(extent: f32, gap: f32, eased: f32) -> f32 {
    (1.0 - eased.clamp(0.0, 1.0)) * (extent.max(0.0) + gap.max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_held_frame_covers_the_new_pane_and_the_gap_then_nothing() {
        assert_eq!(covered(600.0, 6.0, 0.0), 606.0);
        assert_eq!(covered(600.0, 6.0, 1.0), 0.0);
        assert_eq!(covered(600.0, 6.0, 0.5), 303.0);
        // Out-of-range or broken inputs never cover more than all, or less
        // than nothing.
        assert_eq!(covered(600.0, 6.0, 2.0), 0.0);
        assert_eq!(covered(600.0, 6.0, -1.0), 606.0);
        assert_eq!(covered(-5.0, -1.0, 0.0), 0.0);
    }

    #[test]
    fn the_clock_starts_on_the_first_frame_and_eases_to_the_end() {
        let t0 = Instant::now();
        let mut r = Reveal::new(1, 2);
        assert!(r.running(t0 + Duration::from_secs(5)), "not started yet");
        assert_eq!(r.eased(t0 + Duration::from_secs(5)), 0.0, "first frame");
        let start = t0 + Duration::from_secs(5);
        let mid = r.eased(start + Duration::from_millis(110));
        assert!(
            mid > 0.5 && mid < 1.0,
            "ease-out: past half at half time: {mid}"
        );
        assert!(r.running(start + Duration::from_millis(219)));
        assert_eq!(r.eased(start + REVEAL), 1.0);
        assert!(!r.running(start + REVEAL));
    }

    #[test]
    fn a_closing_pane_is_covered_over_the_same_clock() {
        let t0 = Instant::now();
        let mut r = Reveal::closing(1, 2);
        assert_eq!(r.eased(t0), 1.0, "all of the pane shows at the start");
        assert!(r.running(t0 + REVEAL / 2));
        let mid = r.eased(t0 + REVEAL / 2);
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
        assert_eq!(r.eased(t0 + REVEAL * 2), 0.0, "covered at the end");
        assert!(!r.running(t0 + REVEAL));
    }
}

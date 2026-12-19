//! A tab sliding into the strip, and the strip's edge fade
//! (`src/lib/domain/tab-slide.ts`, `window-tab-bar.css`, #1734).
//!
//! A new tab grows from its seed to the strip's tab width over
//! [`SLIDE_IN`], eased by Svelte's `cubicOut`. A new active tab starts from
//! [`ACTIVE_SEED`] (`--tab-seed: min(var(--tab-width), 34px)`), wide enough
//! for its padding and icon, so some tab owns the island on every frame; a
//! tab opening behind the active one starts from nothing. The active tab's
//! close button fades in over the last third of the slide.
//!
//! A closed tab shrinks out over [`SLIDE_OUT`], drawn unselected
//! (`showUnselected`): its width and padding run from the tab's to nothing
//! on `cubicOut`, and its content fades out over the first 60% of that
//! ([`content_alpha`], `tabSlideCss`'s `fade`).

use std::time::{Duration, Instant};

/// `TAB_SLIDE_IN_MS`.
pub const SLIDE_IN: Duration = Duration::from_millis(180);
/// `TAB_SLIDE_OUT_MS`.
pub const SLIDE_OUT: Duration = Duration::from_millis(120);
/// `--tab-seed` of an active tab, in CSS pixels.
pub const ACTIVE_SEED: f32 = 34.0;
/// How far the edge fade ramps past the overlaid scroll button
/// (`--tab-fade-out: calc(var(--tab-fade-in) + 24px)`).
pub const EDGE_FADE: f32 = 24.0;

/// Slide progress after `elapsed` (0 → 1, before easing).
pub fn progress(elapsed: Duration) -> f32 {
    (elapsed.as_secs_f32() / SLIDE_IN.as_secs_f32()).clamp(0.0, 1.0)
}

/// How much of a closed tab is left after `elapsed` (1 → 0, eased): a
/// Svelte outro runs its eased `t` from 1 down to 0.
pub fn shrink(elapsed: Duration) -> f32 {
    let p = (elapsed.as_secs_f32() / SLIDE_OUT.as_secs_f32()).clamp(0.0, 1.0);
    cubic_out(1.0 - p)
}

/// `tabSlideCss`'s `fade`: a sliding tab's content and surface opacity at
/// eased `t`, `clamp(0, t * 2.5 - 1, 1)`.
pub fn content_alpha(t: f32) -> f32 {
    if !t.is_finite() {
        return 1.0;
    }
    (t * 2.5 - 1.0).clamp(0.0, 1.0)
}

/// Svelte's `cubicOut`. Non-finite progress counts as done.
pub fn cubic_out(t: f32) -> f32 {
    if !t.is_finite() {
        return 1.0;
    }
    let f = t.clamp(0.0, 1.0) - 1.0;
    f * f * f + 1.0
}

/// `--tab-grown`: the tab's width at eased progress `p`, from its seed
/// (never wider than the tab) to `width`.
pub fn grown_width(width: f32, active: bool, p: f32) -> f32 {
    let width = width.max(0.0);
    let seed = if active { ACTIVE_SEED.min(width) } else { 0.0 };
    let p = if p.is_finite() {
        p.clamp(0.0, 1.0)
    } else {
        1.0
    };
    seed + (width - seed) * p
}

/// `.tab.active .tab-close`: `clamp(0, slide * 3 - 2, 1)`.
pub fn close_alpha(p: f32) -> f32 {
    if !p.is_finite() {
        return 1.0;
    }
    (p * 3.0 - 2.0).clamp(0.0, 1.0)
}

/// A tab's width easing to a new layout (`--tab-px`'s transition,
/// `window-tab-bar.css`): the other tabs make or take the room of a sliding
/// one over the slide's duration on `cubic-bezier(0.33, 1, 0.68, 1)`, which
/// is `cubicOut`. A change retargets from where the width is, so a tab
/// never jumps mid-ease.
#[derive(Clone, Copy, Debug)]
pub struct WidthEase {
    from: f32,
    to: f32,
    at: Instant,
    over: Duration,
}

impl WidthEase {
    /// At rest on `width`.
    pub fn at_rest(width: f32, now: Instant) -> Self {
        Self {
            from: width,
            to: width,
            at: now,
            over: Duration::ZERO,
        }
    }

    /// The width at `now`.
    pub fn width(&self, now: Instant) -> f32 {
        let p = if self.over.is_zero() {
            1.0
        } else {
            (now.saturating_duration_since(self.at).as_secs_f32() / self.over.as_secs_f32())
                .clamp(0.0, 1.0)
        };
        self.from + (self.to - self.from) * cubic_out(p)
    }

    pub fn running(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.at) < self.over
    }

    /// Eases to `to` over `over` from the current width; a width already
    /// aimed at is left running.
    pub fn retarget(&mut self, to: f32, over: Duration, now: Instant) {
        if (to - self.to).abs() > f32::EPSILON {
            *self = Self {
                from: self.width(now),
                to,
                at: now,
                over,
            };
        }
    }
}

/// Which ends of the strip fade (`fade-start`, `fade-end`): an
/// overflowing strip fades the side that has more to scroll to.
pub fn edge_fade(overflowing: bool, scroll: f32, max_scroll: f32) -> (bool, bool) {
    (
        overflowing && scroll >= 1.0,
        overflowing && scroll < max_scroll - 1.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_active_tab_grows_from_its_seed_and_a_background_tab_from_nothing() {
        assert_eq!(grown_width(180.0, true, 0.0), ACTIVE_SEED);
        assert_eq!(grown_width(180.0, false, 0.0), 0.0);
        assert_eq!(grown_width(180.0, true, 1.0), 180.0);
        // A tab narrower than the seed starts at its own width.
        assert_eq!(grown_width(20.0, true, 0.0), 20.0);
        let mid = grown_width(180.0, true, cubic_out(progress(SLIDE_IN / 2)));
        assert!(mid > 107.0 && mid < 180.0, "eased past halfway: {mid}");
        // Malformed inputs settle on the final width.
        assert_eq!(grown_width(180.0, true, f32::NAN), 180.0);
        assert_eq!(grown_width(-5.0, true, 0.5), 0.0);
        assert_eq!(cubic_out(f32::INFINITY), 1.0);
    }

    #[test]
    fn progress_is_monotone_and_clamped() {
        assert_eq!(progress(Duration::ZERO), 0.0);
        assert_eq!(progress(SLIDE_IN * 4), 1.0);
        let steps: Vec<f32> = (0..=12)
            .map(|i| cubic_out(progress(Duration::from_millis(i * 16))))
            .collect();
        assert!(steps.windows(2).all(|w| w[0] <= w[1]), "{steps:?}");
    }

    #[test]
    fn the_close_button_fades_in_over_the_last_third() {
        assert_eq!(close_alpha(0.5), 0.0);
        assert_eq!(close_alpha(2.0 / 3.0), 0.0);
        assert!((close_alpha(5.0 / 6.0) - 0.5).abs() < 1e-5);
        assert_eq!(close_alpha(1.0), 1.0);
    }

    #[test]
    fn a_closed_tab_shrinks_to_nothing_and_its_content_fades_first() {
        assert_eq!(shrink(Duration::ZERO), 1.0);
        assert_eq!(shrink(SLIDE_OUT), 0.0);
        assert_eq!(shrink(SLIDE_OUT * 3), 0.0);
        // A Svelte outro eases t = cubicOut(1 - p): slow to leave, quick
        // to vanish.
        let mid = shrink(SLIDE_OUT / 2);
        assert!((mid - 0.875).abs() < 1e-3, "{mid}");
        let steps: Vec<f32> = (0..=8).map(|i| shrink(SLIDE_OUT * i / 8)).collect();
        assert!(steps.windows(2).all(|w| w[0] >= w[1]), "{steps:?}");
        assert_eq!(content_alpha(1.0), 1.0);
        assert_eq!(content_alpha(0.4), 0.0);
        assert!((content_alpha(0.6) - 0.5).abs() < 1e-5);
        assert_eq!(content_alpha(f32::NAN), 1.0);
    }

    #[test]
    fn a_width_eases_to_its_target_and_retargets_from_where_it_is() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut w = WidthEase::at_rest(100.0, t0);
        assert_eq!(w.width(at(50)), 100.0);
        w.retarget(160.0, SLIDE_OUT, t0);
        let mid = w.width(at(60));
        assert!(mid > 130.0 && mid < 160.0, "eased past halfway: {mid}");
        assert!(w.running(at(60)) && !w.running(at(120)));
        assert_eq!(w.width(at(500)), 160.0);
        // Retargeting mid-flight starts from the width then, not the end.
        w.retarget(100.0, SLIDE_OUT, at(60));
        assert!((w.width(at(60)) - mid).abs() < 1e-3);
        assert_eq!(w.width(at(500)), 100.0);
        // The same target does not restart the ease.
        let before = w.width(at(100));
        w.retarget(100.0, SLIDE_IN, at(100));
        assert_eq!(w.width(at(100)), before);
    }

    #[test]
    fn only_an_overflowing_strip_fades_and_only_toward_hidden_tabs() {
        assert_eq!(edge_fade(false, 50.0, 100.0), (false, false));
        assert_eq!(edge_fade(true, 0.0, 100.0), (false, true));
        assert_eq!(edge_fade(true, 50.0, 100.0), (true, true));
        assert_eq!(edge_fade(true, 100.0, 100.0), (true, false));
    }
}

//! WHEN a watcher-triggered refresh of one pane's folder runs: the
//! WebView's `state/refresh-manager.ts` policy (#482, `7abe389c5`,
//! `820757a29`) for one directory.
//!
//! - A burst of change events becomes one rescan, [`DEBOUNCE`] after the
//!   first event of the burst. (The WebView restarts its debounce on every
//!   event, so a folder that never stops changing never refreshes; here the
//!   first pending event fixes the deadline, like its mutation origin.)
//! - Consecutive watcher rescans start at least [`MIN_INTERVAL`] apart, so a
//!   busy folder such as `/tmp` is not rescanned continuously.
//! - While a rescan is in flight, events only mark one pending refresh,
//!   which runs after it settles. An in-flight rescan is never dropped for
//!   a newer event, so a listing slower than the event rate still lands.
//! - A listing much slower than its folder's healthy baseline stretches the
//!   interval (up to [`MAX_INTERVAL`]); the slow sample is not learned, so
//!   the next healthy listing restores the normal cadence. A listing under
//!   100 ms is always healthy. (The WebView has no such floor; with a
//!   microsecond clock, scheduler noise alone looked slow.)
//!
//! Any other load of the folder (navigation, F5, a mutation's refresh)
//! covers the events observed before it started: [`Cadence::covered`].

use std::time::{Duration, Instant};

pub const DEBOUNCE: Duration = Duration::from_millis(150);
pub const MIN_INTERVAL: Duration = Duration::from_millis(2000);
pub const MAX_INTERVAL: Duration = Duration::from_millis(8000);
const SLOW_LISTING_MULTIPLIER: f64 = 3.0;
/// A listing faster than this is healthy whatever the baseline: against a
/// microsecond baseline, scheduler noise alone would otherwise look 3x slow
/// and stretch the interval to its maximum.
const SLOW_LISTING_FLOOR: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Default)]
pub struct Cadence {
    /// When the first still-unserved change event arrived.
    pending_since: Option<Instant>,
    /// The running watcher rescan: its load ticket and start.
    in_flight: Option<(u64, Instant)>,
    last_refresh: Option<Instant>,
    /// Smoothed healthy listing time.
    baseline: Option<Duration>,
    interval: Option<Duration>,
}

impl Cadence {
    fn interval(&self) -> Duration {
        self.interval.unwrap_or(MIN_INTERVAL)
    }

    /// A change event arrived. Returns how long to wait before
    /// [`Cadence::start`], or `None` while a rescan is in flight (it is
    /// rescheduled by [`Cadence::finish`]).
    pub fn request(&mut self, now: Instant) -> Option<Duration> {
        self.pending_since.get_or_insert(now);
        if self.in_flight.is_some() {
            return None;
        }
        self.delay(now)
    }

    fn delay(&self, now: Instant) -> Option<Duration> {
        let since = self.pending_since?;
        let debounce = DEBOUNCE.saturating_sub(now.saturating_duration_since(since));
        let interval = self.last_refresh.map_or(Duration::ZERO, |last| {
            self.interval()
                .saturating_sub(now.saturating_duration_since(last))
        });
        Some(debounce.max(interval))
    }

    /// Whether a scheduled refresh should start a rescan now: something is
    /// pending and no rescan is running.
    pub fn ready(&self) -> bool {
        self.pending_since.is_some() && self.in_flight.is_none()
    }

    /// The scheduled refresh fired: whether to start rescan `ticket` now.
    /// False when nothing is pending (another load covered it) or a rescan
    /// is already running.
    pub fn start(&mut self, ticket: u64, now: Instant) -> bool {
        if self.pending_since.is_none() || self.in_flight.is_some() {
            return false;
        }
        self.pending_since = None;
        self.in_flight = Some((ticket, now));
        self.last_refresh = Some(now);
        true
    }

    /// Rescan `ticket` settled (any outcome). Returns the delay for the
    /// refresh that events during it left pending, if any.
    pub fn finish(&mut self, ticket: u64, now: Instant) -> Option<Duration> {
        let (running, started) = self.in_flight?;
        if running != ticket {
            return None;
        }
        self.in_flight = None;
        self.record(now.saturating_duration_since(started));
        self.delay(now)
    }

    /// Another load started: it observes every change made before now, so
    /// pending events are served and a superseded rescan no longer counts.
    pub fn covered(&mut self) {
        self.pending_since = None;
        self.in_flight = None;
    }

    fn record(&mut self, took: Duration) {
        // A zero-length sample (a fake test clock) has nothing to teach.
        if took.is_zero() {
            return;
        }
        if let Some(baseline) = self.baseline {
            if took > SLOW_LISTING_FLOOR
                && took.as_secs_f64() > baseline.as_secs_f64() * SLOW_LISTING_MULTIPLIER
            {
                let factor = (took.as_secs_f64() / baseline.as_secs_f64()).ceil();
                self.interval = Some(
                    MIN_INTERVAL
                        .mul_f64(factor)
                        .clamp(MIN_INTERVAL, MAX_INTERVAL),
                );
                return;
            }
        }
        self.baseline = Some(match self.baseline {
            None => took,
            Some(b) => b.mul_f64(0.75) + took.mul_f64(0.25),
        });
        self.interval = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_burst_becomes_one_refresh_after_the_debounce() {
        let t0 = Instant::now();
        let mut c = Cadence::default();
        assert_eq!(c.request(t0), Some(DEBOUNCE));
        assert_eq!(
            c.request(t0 + ms(100)),
            Some(ms(50)),
            "later events in the burst do not postpone it"
        );
        assert!(c.start(1, t0 + ms(150)));
        assert!(!c.start(2, t0 + ms(150)), "one rescan per burst");
    }

    #[test]
    fn rescans_of_a_busy_folder_are_spaced_by_the_minimum_interval() {
        let t0 = Instant::now();
        let mut c = Cadence::default();
        c.request(t0);
        assert!(c.start(1, t0 + ms(150)));
        assert_eq!(c.finish(1, t0 + ms(150)), None, "nothing pending");
        assert_eq!(
            c.request(t0 + ms(200)),
            Some(ms(1950)),
            "2 s after the last rescan began"
        );
    }

    #[test]
    fn events_during_a_rescan_leave_one_pending_refresh() {
        let t0 = Instant::now();
        let mut c = Cadence::default();
        c.request(t0);
        assert!(c.start(1, t0 + ms(150)));
        for i in 0..50 {
            assert_eq!(
                c.request(t0 + ms(160 + i)),
                None,
                "the rescan is not dropped"
            );
        }
        assert!(!c.start(2, t0 + ms(300)), "no second concurrent rescan");
        let next = c.finish(1, t0 + ms(400)).expect("the pending refresh runs");
        assert_eq!(next, MIN_INTERVAL - ms(250));
        assert_eq!(c.finish(1, t0 + ms(500)), None, "a ticket settles once");
    }

    #[test]
    fn slow_listings_back_off_and_a_healthy_one_restores_the_cadence() {
        let t0 = Instant::now();
        let mut c = Cadence::default();
        let mut now = t0;
        let rescan = |c: &mut Cadence, took: u64, ticket: u64, now: &mut Instant| {
            *now += ms(10_000);
            c.request(*now);
            *now += DEBOUNCE;
            assert!(c.start(ticket, *now));
            *now += ms(took);
            c.finish(ticket, *now);
        };
        rescan(&mut c, 100, 1, &mut now);
        rescan(&mut c, 1000, 2, &mut now);
        assert_eq!(c.interval(), MAX_INTERVAL.min(MIN_INTERVAL * 10));
        rescan(&mut c, 100, 3, &mut now);
        assert_eq!(
            c.interval(),
            MIN_INTERVAL,
            "the slow sample was not learned"
        );
    }

    #[test]
    fn a_fast_listing_never_counts_as_slow() {
        let t0 = Instant::now();
        let mut c = Cadence::default();
        let mut now = t0;
        let rescan = |c: &mut Cadence, took: Duration, ticket: u64, now: &mut Instant| {
            *now += ms(10_000);
            c.request(*now);
            *now += DEBOUNCE;
            assert!(c.start(ticket, *now));
            *now += took;
            c.finish(ticket, *now);
        };
        rescan(&mut c, Duration::from_micros(20), 1, &mut now);
        rescan(&mut c, Duration::from_micros(700), 2, &mut now);
        assert_eq!(
            c.interval(),
            MIN_INTERVAL,
            "35x a microsecond baseline is still a fast listing"
        );
        rescan(&mut c, SLOW_LISTING_FLOOR * 4, 3, &mut now);
        assert!(
            c.interval() > MIN_INTERVAL,
            "a genuinely slow one backs off"
        );
        rescan(&mut c, Duration::from_micros(30), 4, &mut now);
        assert_eq!(c.interval(), MIN_INTERVAL, "and recovers");
    }

    #[test]
    fn another_load_covers_pending_events_and_a_superseded_rescan() {
        let t0 = Instant::now();
        let mut c = Cadence::default();
        c.request(t0);
        assert!(c.start(1, t0 + ms(150)));
        c.request(t0 + ms(200));
        c.covered();
        assert_eq!(
            c.finish(1, t0 + ms(300)),
            None,
            "the dropped rescan is gone"
        );
        assert!(!c.start(2, t0 + ms(400)), "its pending events were served");
        assert!(
            c.request(t0 + ms(500)).is_some(),
            "new events schedule again"
        );
    }
}

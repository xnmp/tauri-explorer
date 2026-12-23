//! The app-wide author-avatar lookup cache (`state/git-avatar-cache.ts`,
//! ADR 0027, #514): one lookup per author email and consent, at most
//! [`MAX_ACTIVE`] at a time, at most [`MAX_ENTRIES`] resolved images kept
//! and [`MAX_ENTRIES`] lookups waiting. Pure bookkeeping, so the
//! scheduling, dedup, cancellation and eviction rules are tested here; the
//! shell's `ui::avatars` runs the lookups and draws the results.
//!
//! The WebView cancels a row's request when the row unmounts. GPUI rows
//! have no unmount, so each view numbers its draws
//! ([`AvatarCache::begin_frame`]) and every request carries the draw it
//! came from: before lookups start, a waiting request not drawn in the
//! view's last two draws (the row scrolled away) is dropped, and waiting
//! lookups start newest first, so newly visible rows are served first. A
//! view that is alive but not drawn (a background tab) numbers no draws of
//! its own, so draws are also counted across all views: a view none of
//! whose last [`AWAY_FRAMES`] app-wide draws were its own has its waiting
//! requests dropped too. A view
//! also cancels its waiting lookups when it goes away or its avatar
//! preferences change ([`AvatarCache::forget`]). Failures are remembered
//! for [`FAILURE_RETRY`] and at most [`MAX_ENTRIES`] of them are kept.

use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, Instant};

use indexmap::IndexMap;

/// Resolved images kept, and lookups allowed to wait (`MAX_ENTRIES`).
pub const MAX_ENTRIES: usize = 256;
/// Lookups running at once (`MAX_ACTIVE`).
pub const MAX_ACTIVE: usize = 4;
/// How long a failed lookup keeps its fallback before a redraw asks again.
/// The WebView asks again on every remount; a GPUI row redraws every frame,
/// so a failure must be remembered or a missing avatar would be looked up
/// on every frame. The platform's own negative disk cache still applies.
pub const FAILURE_RETRY: Duration = Duration::from_secs(300);

/// App-wide draws after which a view that drew in none of them (a
/// background tab, a hidden window) stops waiting for lookups; it asks again
/// when it next draws. About two seconds of another view animating.
pub const AWAY_FRAMES: u64 = 120;

/// What the Gravatar consent row says it sends (`GitGraphColumnMenu.svelte`).
pub const GRAVATAR_NOTE: &str =
    "Sends hashed author emails, including private repositories, to Gravatar.";

/// One lookup: the author's email (trimmed, lower-cased) and whether
/// Gravatar may be asked. Toggling consent asks again.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AvatarKey {
    pub email: String,
    pub gravatar: bool,
}

impl AvatarKey {
    pub fn new(email: &str, gravatar: bool) -> AvatarKey {
        AvatarKey {
            email: email.trim().to_lowercase(),
            gravatar,
        }
    }
}

/// Who waits for a lookup, and the draw of that viewer it was last
/// requested in.
type Waiters<V> = HashMap<V, u64>;

#[derive(Debug)]
enum Slot<T, V> {
    Queued(Waiters<V>),
    Loading(Waiters<V>),
    Ready(T),
    Failed(Instant),
}

impl<T, V> Slot<T, V> {
    fn is_queued(&self) -> bool {
        matches!(self, Slot::Queued(_))
    }

    fn is_loading(&self) -> bool {
        matches!(self, Slot::Loading(_))
    }

    fn is_ready(&self) -> bool {
        matches!(self, Slot::Ready(_))
    }

    fn is_failed(&self) -> bool {
        matches!(self, Slot::Failed(_))
    }
}

/// A finished lookup: the image evicted to stay within [`MAX_ENTRIES`] (its
/// GPU copy must be released too) and the viewers to redraw.
#[derive(Debug, PartialEq)]
pub struct Finished<T, V> {
    pub evicted: Vec<T>,
    pub waiters: Vec<V>,
}

#[derive(Debug)]
pub struct AvatarCache<T, V> {
    /// A key moves to the end when it is requested, resolves or fails, so
    /// the keys in any one of those states stand oldest first.
    slots: IndexMap<AvatarKey, Slot<T, V>>,
    /// Each viewer's current draw, and the app-wide draw it was.
    frames: HashMap<V, (u64, u64)>,
    /// Draws by any viewer.
    drawn: u64,
}

impl<T, V> Default for AvatarCache<T, V> {
    fn default() -> Self {
        Self {
            slots: IndexMap::new(),
            frames: HashMap::new(),
            drawn: 0,
        }
    }
}

impl<T: Clone, V: Clone + Eq + Hash> AvatarCache<T, V> {
    /// `viewer` starts drawing its rows: requests from now on belong to
    /// this draw.
    pub fn begin_frame(&mut self, viewer: &V) {
        self.drawn += 1;
        let frame = self.frames.entry(viewer.clone()).or_default();
        *frame = (frame.0 + 1, self.drawn);
    }

    /// The image for `key` if resolved; otherwise queues its lookup (once)
    /// and records `viewer` to redraw when it lands. `None` means "draw the
    /// initials fallback".
    pub fn request(&mut self, key: &AvatarKey, viewer: V, now: Instant) -> Option<T> {
        let frame = self.frames.get(&viewer).map_or(0, |f| f.0);
        let expired = |at: Instant| now.saturating_duration_since(at) >= FAILURE_RETRY;
        let mut waiters = match self.slots.get_mut(key) {
            Some(Slot::Ready(value)) => return Some(value.clone()),
            Some(Slot::Failed(at)) if !expired(*at) => return None,
            Some(Slot::Loading(waiters)) => {
                waiters.insert(viewer, frame);
                return None;
            }
            Some(Slot::Queued(waiters)) => std::mem::take(waiters),
            Some(Slot::Failed(_)) | None => {
                self.slots
                    .retain(|_, slot| !matches!(slot, Slot::Failed(at) if expired(*at)));
                if self.queued() >= MAX_ENTRIES {
                    self.prune();
                    // Still full of rows drawn just now: the oldest request
                    // gives way, so the row drawn last is never refused.
                    self.trim(Slot::is_queued, MAX_ENTRIES - 1);
                }
                Waiters::new()
            }
        };
        waiters.insert(viewer, frame);
        self.put_last(key.clone(), Slot::Queued(waiters));
        None
    }

    /// The next lookups to start, newest request first, up to the limit,
    /// after dropping the waiting ones no viewer drew lately.
    pub fn start(&mut self) -> Vec<AvatarKey> {
        let free = MAX_ACTIVE.saturating_sub(self.loading());
        if free == 0 || self.queued() == 0 {
            return Vec::new();
        }
        self.prune();
        let queued = self.slots.iter_mut().rev().filter(|(_, s)| s.is_queued());
        queued
            .take(free)
            .map(|(key, slot)| {
                if let Slot::Queued(waiters) = slot {
                    *slot = Slot::Loading(std::mem::take(waiters));
                }
                key.clone()
            })
            .collect()
    }

    /// A lookup ended: keep its image, or remember the failure so the
    /// fallback stays without asking again on every frame.
    pub fn finish(&mut self, key: AvatarKey, value: Option<T>, now: Instant) -> Finished<T, V> {
        let waiters = match self.slots.get_mut(&key) {
            Some(Slot::Loading(waiters)) => std::mem::take(waiters),
            _ => {
                return Finished {
                    evicted: Vec::new(),
                    waiters: Vec::new(),
                }
            }
        };
        self.put_last(key, value.map_or(Slot::Failed(now), Slot::Ready));
        self.trim(Slot::is_failed, MAX_ENTRIES);
        let evicted = match self.trim(Slot::is_ready, MAX_ENTRIES) {
            Some(Slot::Ready(image)) => vec![image],
            _ => Vec::new(),
        };
        Finished {
            evicted,
            waiters: waiters.into_keys().collect(),
        }
    }

    /// `viewer` stopped drawing avatars (closed, or its preferences
    /// changed): it waits for nothing, and lookups nobody waits for leave
    /// the queue (the WebView's `cancel`). Running lookups finish and are
    /// kept.
    pub fn forget(&mut self, viewer: &V) {
        self.frames.remove(viewer);
        self.slots.retain(|_, slot| match slot {
            Slot::Queued(waiters) => {
                waiters.remove(viewer);
                !waiters.is_empty()
            }
            Slot::Loading(waiters) => {
                waiters.remove(viewer);
                true
            }
            Slot::Ready(_) | Slot::Failed(_) => true,
        });
    }

    /// Drops waiting requests whose row was not drawn in its viewer's last
    /// two draws (the current one may still be drawing), and those of
    /// viewers away for [`AWAY_FRAMES`] app-wide draws.
    fn prune(&mut self) {
        let (frames, drawn_now) = (&self.frames, self.drawn);
        self.slots.retain(|_, slot| {
            let Slot::Queued(waiters) = slot else {
                return true;
            };
            waiters.retain(|viewer, drawn| {
                let (own, at) = frames.get(viewer).copied().unwrap_or_default();
                own.saturating_sub(*drawn) <= 1 && drawn_now.saturating_sub(at) <= AWAY_FRAMES
            });
            !waiters.is_empty()
        });
    }

    fn put_last(&mut self, key: AvatarKey, slot: Slot<T, V>) {
        self.slots.shift_remove(&key);
        self.slots.insert(key, slot);
    }

    /// Drops the oldest key in a state that more than `limit` keys are in;
    /// a state grows by one key at a time.
    fn trim(&mut self, state: fn(&Slot<T, V>) -> bool, limit: usize) -> Option<Slot<T, V>> {
        if self.count(state) <= limit {
            return None;
        }
        let oldest = self.slots.values().position(state)?;
        self.slots.shift_remove_index(oldest).map(|(_, slot)| slot)
    }

    fn count(&self, state: fn(&Slot<T, V>) -> bool) -> usize {
        self.slots.values().filter(|slot| state(slot)).count()
    }

    pub fn loading(&self) -> usize {
        self.count(Slot::is_loading)
    }

    pub fn queued(&self) -> usize {
        self.count(Slot::is_queued)
    }

    pub fn resolved(&self) -> usize {
        self.count(Slot::is_ready)
    }

    /// Keys held in any state (tests: the cache stays bounded).
    pub fn held(&self) -> usize {
        self.slots.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: usize) -> AvatarKey {
        AvatarKey::new(&format!("a{n}@example.com"), false)
    }

    #[test]
    fn keys_ignore_case_and_whitespace_but_not_consent() {
        assert_eq!(
            AvatarKey::new(" Ana@Example.COM ", false),
            AvatarKey::new("ana@example.com", false)
        );
        assert_ne!(
            AvatarKey::new("ana@example.com", true),
            AvatarKey::new("ana@example.com", false)
        );
    }

    #[test]
    fn one_lookup_per_key_at_most_four_at_once_newest_first() {
        let now = Instant::now();
        let mut c: AvatarCache<u32, u8> = AvatarCache::default();
        for n in 0..6 {
            assert_eq!(c.request(&key(n), 1, now), None);
        }
        assert_eq!(c.request(&key(0), 2, now), None, "deduplicated");
        let started = c.start();
        assert_eq!(started, vec![key(0), key(5), key(4), key(3)]);
        assert!(c.start().is_empty(), "four at once");
        let done = c.finish(key(0), Some(7), now);
        assert_eq!(done.evicted, Vec::<u32>::new());
        let mut waiters = done.waiters;
        waiters.sort();
        assert_eq!(waiters, vec![1, 2]);
        assert_eq!(c.request(&key(0), 1, now), Some(7));
        assert_eq!(c.start(), vec![key(2)]);
    }

    #[test]
    fn a_failure_keeps_the_fallback_until_the_retry_interval() {
        let now = Instant::now();
        let mut c: AvatarCache<u32, u8> = AvatarCache::default();
        c.request(&key(1), 1, now);
        c.start();
        c.finish(key(1), None, now);
        assert_eq!(c.request(&key(1), 1, now + Duration::from_secs(1)), None);
        assert!(c.start().is_empty(), "no lookup on every frame");
        c.request(&key(1), 1, now + FAILURE_RETRY);
        assert_eq!(c.start(), vec![key(1)], "asked again later");
    }

    #[test]
    fn forgetting_a_viewer_cancels_only_lookups_nobody_else_waits_for() {
        let now = Instant::now();
        let mut c: AvatarCache<u32, u8> = AvatarCache::default();
        for n in 0..6 {
            c.request(&key(n), 1, now);
        }
        assert_eq!(c.start(), vec![key(5), key(4), key(3), key(2)]);
        c.request(&key(1), 2, now);
        c.forget(&1);
        assert_eq!(c.queued(), 1, "key 1 is still wanted by viewer 2");
        assert_eq!(c.start(), Vec::<AvatarKey>::new(), "all slots busy");
        // A running lookup finishes and is kept, with nobody to redraw.
        let done = c.finish(key(5), Some(5), now);
        assert!(done.waiters.is_empty());
        assert_eq!(c.request(&key(5), 3, now), Some(5));
        assert_eq!(c.start(), vec![key(1)]);
        // A cancelled key is looked up again when it is drawn again.
        c.request(&key(0), 1, now);
        assert_eq!(c.queued(), 1);
    }

    #[test]
    fn resolved_images_are_bounded_oldest_first_and_waiting_lookups_too() {
        let now = Instant::now();
        let mut c: AvatarCache<usize, u8> = AvatarCache::default();
        let mut evicted = Vec::new();
        for n in 0..MAX_ENTRIES + 2 {
            c.request(&key(n), 1, now);
            for k in c.start() {
                evicted.extend(c.finish(k, Some(n), now).evicted);
            }
        }
        assert_eq!(c.resolved(), MAX_ENTRIES);
        assert_eq!(evicted, vec![0, 1]);
        assert_eq!(c.request(&key(0), 1, now), None, "evicted keys load again");

        let mut c: AvatarCache<usize, u8> = AvatarCache::default();
        for n in 0..MAX_ENTRIES + 10 {
            c.request(&key(n), 1, now);
        }
        assert_eq!(c.queued(), MAX_ENTRIES, "pending lookups are capped");
    }

    /// Review: 10k failing authors held 10k slots. Failures expire after
    /// the retry interval and at most MAX_ENTRIES are kept.
    #[test]
    fn failures_are_bounded_and_expire() {
        let now = Instant::now();
        let mut c: AvatarCache<u32, u8> = AvatarCache::default();
        for n in 0..10_000 {
            c.request(&key(n), 1, now);
            for k in c.start() {
                c.finish(k, None, now);
            }
        }
        assert!(c.held() <= MAX_ENTRIES + MAX_ACTIVE, "held {}", c.held());
        // The newest failures still keep their fallback without a lookup.
        c.request(&key(9_999), 1, now);
        assert!(c.start().is_empty());
        // Past the window every one of them is forgotten.
        c.request(&key(0), 1, now + FAILURE_RETRY);
        assert_eq!(c.held(), 1, "only the fresh request is left");
    }

    /// Review: after a fast scroll, off-screen requests filled the queue,
    /// newly drawn rows were refused and off-screen lookups still ran.
    /// Requests not drawn in the viewer's last two draws are dropped before
    /// lookups start, and the newest draw is served first.
    #[test]
    fn rows_scrolled_away_give_way_to_newly_drawn_rows() {
        let now = Instant::now();
        let mut c: AvatarCache<u32, u8> = AvatarCache::default();
        // Draw 1: four lookups start, the rest of a full screen waits.
        c.begin_frame(&1);
        for n in 0..300 {
            c.request(&key(n), 1, now);
        }
        assert_eq!(c.queued(), MAX_ENTRIES, "the queue is bounded");
        let first = c.start();
        assert_eq!(first.len(), MAX_ACTIVE);
        // Scrolled: draws 2 and 3 show other authors.
        c.begin_frame(&1);
        c.begin_frame(&1);
        for n in 1000..1010 {
            assert_eq!(c.request(&key(n), 1, now), None, "never refused");
        }
        for k in first {
            c.finish(k, Some(1), now);
        }
        let next = c.start();
        assert_eq!(next, vec![key(1009), key(1008), key(1007), key(1006)]);
        assert_eq!(c.queued(), 6, "the scrolled-away requests were dropped");
        // A row still drawn every frame keeps its place.
        c.begin_frame(&1);
        c.request(&key(1005), 1, now);
        c.begin_frame(&1);
        c.request(&key(1005), 1, now);
        for k in next {
            c.finish(k, Some(1), now);
        }
        assert_eq!(c.start(), vec![key(1005)]);
    }

    /// A view that has not drawn again keeps its requests: a still screen
    /// is not a scroll.
    #[test]
    fn a_still_view_keeps_its_waiting_requests() {
        let now = Instant::now();
        let mut c: AvatarCache<u32, u8> = AvatarCache::default();
        c.begin_frame(&1);
        for n in 0..8 {
            c.request(&key(n), 1, now);
        }
        let first = c.start();
        for k in first {
            c.finish(k, Some(1), now);
        }
        assert_eq!(c.start().len(), 4, "the rest still load");
    }

    /// A background tab's view stays alive but draws nothing: once other
    /// views have drawn for [`AWAY_FRAMES`], its waiting lookups no longer
    /// run, and it asks again when it draws.
    #[test]
    fn a_view_that_stops_drawing_while_others_draw_stops_waiting() {
        let now = Instant::now();
        let mut c: AvatarCache<u32, u8> = AvatarCache::default();
        c.begin_frame(&1);
        for n in 0..8 {
            c.request(&key(n), 1, now);
        }
        for _ in 0..AWAY_FRAMES {
            c.begin_frame(&2);
        }
        assert_eq!(c.start().len(), 4, "not away yet");
        c.begin_frame(&2);
        for k in [0, 1, 2, 3] {
            // the four running finish; the waiting four belong to view 1
            c.finish(key(7 - k), Some(1), now);
        }
        assert!(
            c.start().is_empty(),
            "view 1 is away: nothing of its starts"
        );
        assert_eq!(c.queued(), 0);
        c.begin_frame(&1);
        c.request(&key(0), 1, now);
        assert_eq!(c.start(), vec![key(0)], "drawn again, it asks again");
    }

    #[test]
    fn a_stale_finish_is_ignored() {
        let now = Instant::now();
        let mut c: AvatarCache<u32, u8> = AvatarCache::default();
        let done = c.finish(key(1), Some(1), now);
        assert!(done.waiters.is_empty() && done.evicted.is_empty());
        assert_eq!(c.loading(), 0);
    }
}

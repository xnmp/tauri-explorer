//! The app-wide author-avatar lookup cache (`state/git-avatar-cache.ts`,
//! ADR 0027, #514): one lookup per author email and consent, at most
//! [`MAX_ACTIVE`] at a time, at most [`MAX_ENTRIES`] resolved images kept
//! and [`MAX_ENTRIES`] lookups waiting. Pure bookkeeping, so the
//! scheduling, dedup, cancellation and eviction rules are tested here; the
//! shell's `ui::avatars` runs the lookups and draws the results.
//!
//! The WebView cancels a row's request when the row unmounts. GPUI rows
//! have no unmount, so a view cancels its waiting lookups when it goes
//! away or its avatar preferences change ([`AvatarCache::forget`]), and
//! waiting lookups start newest first: the rows drawn last are the ones on
//! screen.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::Hash;
use std::time::{Duration, Instant};

/// Resolved images kept, and lookups allowed to wait (`MAX_ENTRIES`).
pub const MAX_ENTRIES: usize = 256;
/// Lookups running at once (`MAX_ACTIVE`).
pub const MAX_ACTIVE: usize = 4;
/// How long a failed lookup keeps its fallback before a redraw asks again.
/// The WebView asks again on every remount; a GPUI row redraws every frame,
/// so a failure must be remembered or a missing avatar would be looked up
/// on every frame. The platform's own negative disk cache still applies.
pub const FAILURE_RETRY: Duration = Duration::from_secs(300);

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

#[derive(Debug, Clone, PartialEq)]
enum Slot<T> {
    Queued,
    Loading,
    Ready(T),
    Failed(Instant),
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
    slots: HashMap<AvatarKey, Slot<T>>,
    /// Resolved keys, oldest first (the WebView's insertion-order eviction).
    resolved: VecDeque<AvatarKey>,
    /// Waiting lookups, newest last.
    queue: VecDeque<AvatarKey>,
    loading: usize,
    waiters: HashMap<AvatarKey, HashSet<V>>,
}

impl<T, V> Default for AvatarCache<T, V> {
    fn default() -> Self {
        Self {
            slots: HashMap::new(),
            resolved: VecDeque::new(),
            queue: VecDeque::new(),
            loading: 0,
            waiters: HashMap::new(),
        }
    }
}

impl<T: Clone, V: Clone + Eq + Hash> AvatarCache<T, V> {
    /// The image for `key` if resolved; otherwise queues its lookup (once)
    /// and records `viewer` to redraw when it lands. `None` means "draw the
    /// initials fallback".
    pub fn request(&mut self, key: &AvatarKey, viewer: V, now: Instant) -> Option<T> {
        match self.slots.get(key) {
            Some(Slot::Ready(value)) => return Some(value.clone()),
            Some(Slot::Failed(at)) if now.saturating_duration_since(*at) < FAILURE_RETRY => {
                return None
            }
            Some(Slot::Loading) => {}
            Some(Slot::Queued) => {
                if let Some(i) = self.queue.iter().position(|k| k == key) {
                    let k = self.queue.remove(i).expect("queued");
                    self.queue.push_back(k);
                }
            }
            None | Some(Slot::Failed(_)) => {
                if self.queue.len() >= MAX_ENTRIES {
                    // The WebView refuses lookups past its pending limit.
                    return None;
                }
                self.slots.insert(key.clone(), Slot::Queued);
                self.queue.push_back(key.clone());
            }
        }
        self.waiters.entry(key.clone()).or_default().insert(viewer);
        None
    }

    /// The next lookups to start, newest request first, up to the limit.
    pub fn start(&mut self) -> Vec<AvatarKey> {
        let mut started = Vec::new();
        while self.loading < MAX_ACTIVE {
            let Some(key) = self.queue.pop_back() else {
                break;
            };
            self.slots.insert(key.clone(), Slot::Loading);
            self.loading += 1;
            started.push(key);
        }
        started
    }

    /// A lookup ended: keep its image, or remember the failure so the
    /// fallback stays without asking again on every frame.
    pub fn finish(&mut self, key: AvatarKey, value: Option<T>, now: Instant) -> Finished<T, V> {
        let mut done = Finished {
            evicted: Vec::new(),
            waiters: Vec::new(),
        };
        if !matches!(self.slots.get(&key), Some(Slot::Loading)) {
            return done;
        }
        self.loading -= 1;
        done.waiters = self
            .waiters
            .remove(&key)
            .map(|w| w.into_iter().collect())
            .unwrap_or_default();
        match value {
            Some(value) => {
                self.slots.insert(key.clone(), Slot::Ready(value));
                self.resolved.push_back(key);
                while self.resolved.len() > MAX_ENTRIES {
                    let old = self.resolved.pop_front().expect("over capacity");
                    if let Some(Slot::Ready(image)) = self.slots.remove(&old) {
                        done.evicted.push(image);
                    }
                }
            }
            None => {
                self.slots.insert(key, Slot::Failed(now));
            }
        }
        done
    }

    /// `viewer` stopped drawing avatars (closed, or its preferences
    /// changed): it waits for nothing, and lookups nobody waits for leave
    /// the queue (the WebView's `cancel`). Running lookups finish and are
    /// kept.
    pub fn forget(&mut self, viewer: &V) {
        self.waiters.retain(|_, w| {
            w.remove(viewer);
            !w.is_empty()
        });
        let waiters = &self.waiters;
        let slots = &mut self.slots;
        self.queue.retain(|key| {
            let wanted = waiters.contains_key(key);
            if !wanted {
                slots.remove(key);
            }
            wanted
        });
    }

    pub fn loading(&self) -> usize {
        self.loading
    }

    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    pub fn resolved(&self) -> usize {
        self.resolved.len()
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

    #[test]
    fn a_stale_finish_is_ignored() {
        let now = Instant::now();
        let mut c: AvatarCache<u32, u8> = AvatarCache::default();
        let done = c.finish(key(1), Some(1), now);
        assert!(done.waiters.is_empty() && done.evicted.is_empty());
        assert_eq!(c.loading(), 0);
    }
}
